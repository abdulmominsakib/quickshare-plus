use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use p256::ecdh::diffie_hellman;
use p256::elliptic_curve::sec1::{FromEncodedPoint, ToEncodedPoint};
use p256::{EncodedPoint, FieldBytes, PublicKey, SecretKey};
use prost::Message;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256, Sha512};

use crate::error::{QspError, Result};
use crate::proto::securegcm::{
    ukey2_alert::AlertType, DeviceToDeviceMessage, GcmMetadata, Type as GcmType, Ukey2Alert,
    Ukey2ClientFinished, Ukey2ClientInit, Ukey2HandshakeCipher, Ukey2Message, Ukey2ServerInit,
    ukey2_client_init::CipherCommitment, ukey2_message::Type as Ukey2MsgType,
};
use crate::proto::securemessage::{
    EcP256PublicKey, EncScheme, GenericPublicKey, Header, HeaderAndBody, PublicKeyType,
    SecureMessage, SigScheme,
};

type Aes256CbcEnc = cbc::Encryptor<aes::Aes256>;
type Aes256CbcDec = cbc::Decryptor<aes::Aes256>;
type HmacSha256 = Hmac<Sha256>;

const NEXT_PROTOCOL: &str = "AES_256_CBC-HMAC_SHA256";
const SANE_FRAME_LENGTH: usize = 5 * 1024 * 1024;

/// SHA256("D2D")
const D2D_SALT: [u8; 32] = [
    0x82, 0xAA, 0x55, 0xA0, 0xD3, 0x97, 0xF8, 0x83, 0x46, 0xCA, 0x1C, 0xEE, 0x8D, 0x39, 0x09,
    0xB9, 0x5F, 0x13, 0xFA, 0x7D, 0xEB, 0x1D, 0x4A, 0xB3, 0x83, 0x76, 0xB8, 0x25, 0x6D, 0xA8,
    0x55, 0x10,
];

/// Encode an unsigned 32-byte coordinate as signed big-endian two's complement
/// (prepending 0x00 if MSB is set, matching Java BigInteger / SwiftECC asSignedBytes).
pub fn encode_signed_coord(bytes: &[u8]) -> Vec<u8> {
    let mut trimmed = bytes;
    while trimmed.len() > 1 && trimmed[0] == 0 {
        trimmed = &trimmed[1..];
    }
    if trimmed[0] & 0x80 != 0 {
        let mut out = Vec::with_capacity(trimmed.len() + 1);
        out.push(0);
        out.extend_from_slice(trimmed);
        out
    } else {
        trimmed.to_vec()
    }
}

/// Decode a signed big-endian coordinate into a fixed 32-byte array.
pub fn decode_coord_32(bytes: &[u8]) -> Result<[u8; 32]> {
    let mut out = [0u8; 32];
    if bytes.is_empty() {
        return Err(QspError::Ukey2("Empty EC coordinate".into()));
    }
    let slice = if bytes.len() > 32 {
        // Strip leading sign extension bytes (e.g. 0x00)
        let extra = bytes.len() - 32;
        if bytes[..extra].iter().any(|&b| b != 0) {
            return Err(QspError::Ukey2("EC coordinate overflows 32 bytes".into()));
        }
        &bytes[extra..]
    } else {
        bytes
    };
    let offset = 32 - slice.len();
    out[offset..].copy_from_slice(slice);
    Ok(out)
}

pub fn public_key_to_generic_proto(pk: &PublicKey) -> GenericPublicKey {
    let point = pk.to_encoded_point(false);
    let x = point.x().expect("uncompressed point has x");
    let y = point.y().expect("uncompressed point has y");
    GenericPublicKey {
        r#type: PublicKeyType::EcP256 as i32,
        ec_p256_public_key: Some(EcP256PublicKey {
            x: encode_signed_coord(x.as_slice()),
            y: encode_signed_coord(y.as_slice()),
        }),
        rsa2048_public_key: None,
        dh2048_public_key: None,
    }
}

pub fn generic_proto_to_public_key(proto: &GenericPublicKey) -> Result<PublicKey> {
    let ec = proto
        .ec_p256_public_key
        .as_ref()
        .ok_or_else(|| QspError::Ukey2("Missing ec_p256_public_key".into()))?;
    let x = decode_coord_32(&ec.x)?;
    let y = decode_coord_32(&ec.y)?;
    let encoded = EncodedPoint::from_affine_coordinates(
        FieldBytes::from_slice(&x),
        FieldBytes::from_slice(&y),
        false,
    );
    Option::from(PublicKey::from_encoded_point(&encoded))
        .ok_or_else(|| QspError::Ukey2("Invalid NIST P-256 point".into()))
}

pub fn hkdf_sha256(salt: &[u8], ikm: &[u8], info: &[u8], len: usize) -> Vec<u8> {
    let hk = Hkdf::<Sha256>::new(Some(salt), ikm);
    let mut okm = vec![0u8; len];
    hk.expand(info, &mut okm)
        .expect("HKDF output length within SHA256 limits");
    okm
}

/// Exact Google Nearby Share / Quick Share 4-digit PIN derivation from the 32-byte UKEY2 auth string.
pub fn pin_code_from_auth_key(auth_key: &[u8]) -> String {
    let mut hash: i32 = 0;
    let mut multiplier: i32 = 1;
    for &b in auth_key {
        let signed = (b as i8) as i32;
        hash = (hash + signed * multiplier) % 9973;
        multiplier = (multiplier * 31) % 9973;
    }
    format!("{:04}", hash.abs())
}

pub fn build_ukey2_alert(alert_type: AlertType, message: Option<&str>) -> Vec<u8> {
    let alert = Ukey2Alert {
        r#type: Some(alert_type as i32),
        error_message: message.map(str::to_string),
    };
    let msg = Ukey2Message {
        message_type: Some(Ukey2MsgType::Alert as i32),
        message_data: Some(alert.encode_to_vec()),
    };
    msg.encode_to_vec()
}

pub struct DerivedKeys {
    pub auth_string: [u8; 32],
    pub pin_code: String,
    pub peer_fingerprint: String,
    pub encrypt_key: [u8; 32],
    pub send_hmac_key: [u8; 32],
    pub decrypt_key: [u8; 32],
    pub recv_hmac_key: [u8; 32],
}

pub fn derive_ukey2_keys(
    local_secret: &SecretKey,
    peer_public: &PublicKey,
    client_init_raw: &[u8],
    server_init_raw: &[u8],
    is_server: bool,
) -> DerivedKeys {
    let shared = diffie_hellman(local_secret.to_nonzero_scalar(), peer_public.as_affine());
    let dhs = shared.raw_secret_bytes();
    let derived_secret = Sha256::digest(dhs.as_slice());

    let mut ukey_info = Vec::with_capacity(client_init_raw.len() + server_init_raw.len());
    ukey_info.extend_from_slice(client_init_raw);
    ukey_info.extend_from_slice(server_init_raw);

    let auth_vec = hkdf_sha256(b"UKEY2 v1 auth", &derived_secret, &ukey_info, 32);
    let next_secret = hkdf_sha256(b"UKEY2 v1 next", &derived_secret, &ukey_info, 32);

    let mut auth_string = [0u8; 32];
    auth_string.copy_from_slice(&auth_vec);
    let pin_code = pin_code_from_auth_key(&auth_string);

    let d2d_client = hkdf_sha256(&D2D_SALT, &next_secret, b"client", 32);
    let d2d_server = hkdf_sha256(&D2D_SALT, &next_secret, b"server", 32);

    let smsg_salt = Sha256::digest(b"SecureMessage");
    let client_enc = hkdf_sha256(&smsg_salt, &d2d_client, b"ENC:2", 32);
    let client_sig = hkdf_sha256(&smsg_salt, &d2d_client, b"SIG:1", 32);
    let server_enc = hkdf_sha256(&smsg_salt, &d2d_server, b"ENC:2", 32);
    let server_sig = hkdf_sha256(&smsg_salt, &d2d_server, b"SIG:1", 32);

    let mut encrypt_key = [0u8; 32];
    let mut send_hmac_key = [0u8; 32];
    let mut decrypt_key = [0u8; 32];
    let mut recv_hmac_key = [0u8; 32];

    if is_server {
        decrypt_key.copy_from_slice(&client_enc);
        recv_hmac_key.copy_from_slice(&client_sig);
        encrypt_key.copy_from_slice(&server_enc);
        send_hmac_key.copy_from_slice(&server_sig);
    } else {
        decrypt_key.copy_from_slice(&server_enc);
        recv_hmac_key.copy_from_slice(&server_sig);
        encrypt_key.copy_from_slice(&client_enc);
        send_hmac_key.copy_from_slice(&client_sig);
    }

    // Ephemeral ECDH peer key fingerprint (used unless QR identity overrides it)
    let peer_sec1 = peer_public.to_encoded_point(true);
    let fp_hash = Sha256::digest(peer_sec1.as_bytes());
    let peer_fingerprint = format!("ecdh:{}", hex_encode(&fp_hash[..16]));

    DerivedKeys {
        auth_string,
        pin_code,
        peer_fingerprint,
        encrypt_key,
        send_hmac_key,
        decrypt_key,
        recv_hmac_key,
    }
}

pub struct Ukey2ClientHandshake {
    secret_key: SecretKey,
    pub client_init_raw: Vec<u8>,
    pub client_finish_raw: Vec<u8>,
}

impl Ukey2ClientHandshake {
    pub fn start() -> Self {
        let secret_key = SecretKey::random(&mut OsRng);
        let public_key = secret_key.public_key();

        let client_finished = Ukey2ClientFinished {
            public_key: Some(public_key_to_generic_proto(&public_key).encode_to_vec()),
        };
        let finish_msg = Ukey2Message {
            message_type: Some(Ukey2MsgType::ClientFinish as i32),
            message_data: Some(client_finished.encode_to_vec()),
        };
        let client_finish_raw = finish_msg.encode_to_vec();
        let commitment = Sha512::digest(&client_finish_raw).to_vec();

        let mut random = vec![0u8; 32];
        OsRng.fill_bytes(&mut random);

        let client_init = Ukey2ClientInit {
            version: Some(1),
            random: Some(random),
            cipher_commitments: vec![CipherCommitment {
                handshake_cipher: Some(Ukey2HandshakeCipher::P256Sha512 as i32),
                commitment: Some(commitment),
            }],
            next_protocol: Some(NEXT_PROTOCOL.to_string()),
        };

        let init_msg = Ukey2Message {
            message_type: Some(Ukey2MsgType::ClientInit as i32),
            message_data: Some(client_init.encode_to_vec()),
        };
        let client_init_raw = init_msg.encode_to_vec();

        Self {
            secret_key,
            client_init_raw,
            client_finish_raw,
        }
    }

    pub fn finish(&self, server_init_raw: &[u8]) -> Result<DerivedKeys> {
        let msg = Ukey2Message::decode(server_init_raw)?;
        if msg.message_type != Some(Ukey2MsgType::ServerInit as i32) {
            return Err(QspError::Ukey2("Expected Ukey2ServerInit".into()));
        }
        let data = msg
            .message_data
            .as_deref()
            .ok_or_else(|| QspError::Ukey2("Missing ServerInit payload".into()))?;
        let server_init = Ukey2ServerInit::decode(data)?;
        if server_init.version != Some(1) {
            return Err(QspError::Ukey2("Unsupported UKEY2 version".into()));
        }
        if server_init.random.as_deref().map(len_is_32) != Some(true) {
            return Err(QspError::Ukey2("Invalid ServerInit random length".into()));
        }
        if server_init.handshake_cipher != Some(Ukey2HandshakeCipher::P256Sha512 as i32) {
            return Err(QspError::Ukey2("Unsupported UKEY2 handshake cipher".into()));
        }
        let pk_bytes = server_init
            .public_key
            .as_deref()
            .ok_or_else(|| QspError::Ukey2("Missing ServerInit public key".into()))?;
        let generic_pk = GenericPublicKey::decode(pk_bytes)?;
        let peer_pk = generic_proto_to_public_key(&generic_pk)?;

        Ok(derive_ukey2_keys(
            &self.secret_key,
            &peer_pk,
            &self.client_init_raw,
            server_init_raw,
            false,
        ))
    }
}

pub struct Ukey2ServerHandshake {
    secret_key: SecretKey,
    client_init_raw: Vec<u8>,
    server_init_raw: Vec<u8>,
    commitment: Vec<u8>,
}

impl Ukey2ServerHandshake {
    pub fn handle_client_init(client_init_raw: &[u8]) -> Result<Self> {
        let msg = Ukey2Message::decode(client_init_raw)?;
        if msg.message_type != Some(Ukey2MsgType::ClientInit as i32) {
            return Err(QspError::Ukey2("Expected Ukey2ClientInit".into()));
        }
        let data = msg
            .message_data
            .as_deref()
            .ok_or_else(|| QspError::Ukey2("Missing ClientInit data".into()))?;
        let client_init = Ukey2ClientInit::decode(data)?;
        if client_init.version != Some(1) {
            return Err(QspError::Ukey2("Bad UKEY2 version".into()));
        }
        if client_init.random.as_deref().map(len_is_32) != Some(true) {
            return Err(QspError::Ukey2("Bad UKEY2 client random".into()));
        }
        if client_init.next_protocol.as_deref() != Some(NEXT_PROTOCOL) {
            return Err(QspError::Ukey2("Unsupported UKEY2 next_protocol".into()));
        }
        let commitment = client_init
            .cipher_commitments
            .iter()
            .find(|c| c.handshake_cipher == Some(Ukey2HandshakeCipher::P256Sha512 as i32))
            .and_then(|c| c.commitment.clone())
            .ok_or_else(|| QspError::Ukey2("No P256_SHA512 cipher commitment".into()))?;

        let secret_key = SecretKey::random(&mut OsRng);
        let public_key = secret_key.public_key();
        let mut random = vec![0u8; 32];
        OsRng.fill_bytes(&mut random);

        let server_init = Ukey2ServerInit {
            version: Some(1),
            random: Some(random),
            handshake_cipher: Some(Ukey2HandshakeCipher::P256Sha512 as i32),
            public_key: Some(public_key_to_generic_proto(&public_key).encode_to_vec()),
        };
        let server_msg = Ukey2Message {
            message_type: Some(Ukey2MsgType::ServerInit as i32),
            message_data: Some(server_init.encode_to_vec()),
        };
        let server_init_raw = server_msg.encode_to_vec();

        Ok(Self {
            secret_key,
            client_init_raw: client_init_raw.to_vec(),
            server_init_raw,
            commitment,
        })
    }

    pub fn server_init_bytes(&self) -> &[u8] {
        &self.server_init_raw
    }

    pub fn finish(&self, client_finish_raw: &[u8]) -> Result<DerivedKeys> {
        let msg = Ukey2Message::decode(client_finish_raw)?;
        if msg.message_type != Some(Ukey2MsgType::ClientFinish as i32) {
            return Err(QspError::Ukey2("Expected Ukey2ClientFinish".into()));
        }
        let data = msg
            .message_data
            .as_deref()
            .ok_or_else(|| QspError::Ukey2("Missing ClientFinish data".into()))?;

        let raw_hash = Sha512::digest(client_finish_raw);
        let data_hash = Sha512::digest(data);
        if self.commitment != raw_hash.as_slice() && self.commitment != data_hash.as_slice() {
            return Err(QspError::Ukey2("UKEY2 commitment verification failed".into()));
        }

        let client_finish = Ukey2ClientFinished::decode(data)?;
        let pk_bytes = client_finish
            .public_key
            .as_deref()
            .ok_or_else(|| QspError::Ukey2("Missing ClientFinish public_key".into()))?;
        let generic_pk = GenericPublicKey::decode(pk_bytes)?;
        let peer_pk = generic_proto_to_public_key(&generic_pk)?;

        Ok(derive_ukey2_keys(
            &self.secret_key,
            &peer_pk,
            &self.client_init_raw,
            &self.server_init_raw,
            true,
        ))
    }
}

fn len_is_32(b: &[u8]) -> bool {
    b.len() == 32
}

pub struct SecureChannel {
    encrypt_key: [u8; 32],
    send_hmac_key: [u8; 32],
    decrypt_key: [u8; 32],
    recv_hmac_key: [u8; 32],
    send_seq: i32,
    recv_seq: i32,
}

impl SecureChannel {
    pub fn new(keys: &DerivedKeys) -> Self {
        Self {
            encrypt_key: keys.encrypt_key,
            send_hmac_key: keys.send_hmac_key,
            decrypt_key: keys.decrypt_key,
            recv_hmac_key: keys.recv_hmac_key,
            send_seq: 0,
            recv_seq: 0,
        }
    }

    pub fn encrypt_frame(&mut self, offline_frame_bytes: Vec<u8>) -> Result<Vec<u8>> {
        self.send_seq += 1;
        let d2d = DeviceToDeviceMessage {
            message: Some(offline_frame_bytes),
            sequence_number: Some(self.send_seq),
        };
        let plaintext = d2d.encode_to_vec();

        let mut iv = [0u8; 16];
        OsRng.fill_bytes(&mut iv);

        let ct = Aes256CbcEnc::new((&self.encrypt_key).into(), (&iv).into())
            .encrypt_padded_vec_mut::<Pkcs7>(&plaintext);

        let md = GcmMetadata {
            r#type: GcmType::DeviceToDeviceMessage as i32,
            version: Some(1),
        };
        let hb = HeaderAndBody {
            header: Header {
                signature_scheme: SigScheme::HmacSha256 as i32,
                encryption_scheme: EncScheme::Aes256Cbc as i32,
                verification_key_id: None,
                decryption_key_id: None,
                iv: Some(iv.to_vec()),
                public_metadata: Some(md.encode_to_vec()),
                associated_data_length: None,
            },
            body: ct,
        };
        let hb_bytes = hb.encode_to_vec();

        let mut mac = <HmacSha256 as Mac>::new_from_slice(&self.send_hmac_key)
            .map_err(|_| QspError::Protocol("HMAC key error".into()))?;
        mac.update(&hb_bytes);
        let signature = mac.finalize().into_bytes().to_vec();

        let smsg = SecureMessage {
            header_and_body: hb_bytes,
            signature,
        };
        Ok(smsg.encode_to_vec())
    }

    pub fn decrypt_frame(&mut self, smsg_bytes: &[u8]) -> Result<Vec<u8>> {
        let smsg = SecureMessage::decode(smsg_bytes)?;
        let mut mac = <HmacSha256 as Mac>::new_from_slice(&self.recv_hmac_key)
            .map_err(|_| QspError::Protocol("HMAC key error".into()))?;
        mac.update(&smsg.header_and_body);
        mac.verify_slice(&smsg.signature)
            .map_err(|_| QspError::Protocol("SecureMessage HMAC verification failed".into()))?;

        let hb = HeaderAndBody::decode(smsg.header_and_body.as_slice())?;
        if hb.header.encryption_scheme != EncScheme::Aes256Cbc as i32
            || hb.header.signature_scheme != SigScheme::HmacSha256 as i32
        {
            return Err(QspError::Protocol("Unsupported SecureMessage cipher".into()));
        }
        let iv = hb
            .header
            .iv
            .as_deref()
            .filter(|iv| iv.len() == 16)
            .ok_or_else(|| QspError::Protocol("Invalid SecureMessage IV".into()))?;
        if hb.body.is_empty() || hb.body.len() % 16 != 0 || hb.body.len() > SANE_FRAME_LENGTH {
            return Err(QspError::Protocol("Malformed encrypted payload".into()));
        }

        let plaintext = Aes256CbcDec::new((&self.decrypt_key).into(), iv.into())
            .decrypt_padded_vec_mut::<Pkcs7>(&hb.body)
            .map_err(|_| QspError::Protocol("AES-256-CBC decryption failed".into()))?;

        let d2d = DeviceToDeviceMessage::decode(plaintext.as_slice())?;
        self.recv_seq += 1;
        if d2d.sequence_number != Some(self.recv_seq) {
            return Err(QspError::Protocol(format!(
                "Sequence mismatch: expected {}, got {:?}",
                self.recv_seq, d2d.sequence_number
            )));
        }
        d2d.message
            .ok_or(QspError::MissingField("DeviceToDeviceMessage.message"))
    }
}

pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

/// Derive a stable fingerprint from a peer's announced name and device type.
/// Returns `None` for empty or generic fallback names like `"Nearby Device"`.
pub fn device_fingerprint(name: &str, device_type: crate::types::DeviceType) -> Option<String> {
    let normalized: String = name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    const GENERIC_NAMES: [&str; 11] = [
        "nearby device",
        "phone",
        "tablet",
        "laptop",
        "mac",
        "pc",
        "windows",
        "computer",
        "android",
        "quick share",
        "device",
    ];
    if normalized.is_empty() || GENERIC_NAMES.contains(&normalized.as_str()) {
        return None;
    }
    let mut hasher = Sha256::new();
    hasher.update(b"qsp-device:v1:");
    hasher.update([device_type.to_raw()]);
    hasher.update(b":");
    hasher.update(normalized.as_bytes());
    let digest = hasher.finalize();
    Some(format!("dev:{}", hex_encode(&digest[..16])))
}
