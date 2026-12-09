use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes128Gcm, Nonce};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hmac::{Hmac, Mac};
use p256::ecdsa::signature::{Signer, Verifier};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use rand::rngs::OsRng;
use sha2::{Digest, Sha256};
use url::Url;

use crate::crypto::{hex_encode, hkdf_sha256};
use crate::error::{QspError, Result};

type HmacSha256 = Hmac<Sha256>;

/// Outbound sender QR session: generates a P-256 keypair and Quick Share URL
/// `https://quickshare.google/qrcode#key=...` so an Android/receiver can scan it.
pub struct QuickShareQrSender {
    signing_key: SigningKey,
    pub qr_url: String,
    pub advertising_token: Vec<u8>,
    name_encryption_key: [u8; 16],
}

impl QuickShareQrSender {
    pub fn generate() -> Self {
        let signing_key = SigningKey::random(&mut OsRng);
        let verifying_key = signing_key.verifying_key();
        let compressed = verifying_key.to_encoded_point(true);
        let compressed_bytes = compressed.as_bytes();
        assert_eq!(compressed_bytes.len(), 33);

        // 2-byte zero version prefix + 33-byte SEC1 compressed P-256 point = 35 bytes -> 47-char base64url
        let mut key_data = Vec::with_capacity(35);
        key_data.extend_from_slice(&[0x00, 0x00]);
        key_data.extend_from_slice(compressed_bytes);

        let encoded = URL_SAFE_NO_PAD.encode(&key_data);
        let qr_url = format!("https://quickshare.google/qrcode#key={encoded}");

        let advertising_token = hkdf_sha256(&[], &key_data, b"advertisingContext", 16);
        let enc_key_vec = hkdf_sha256(&[], &key_data, b"encryptionKey", 16);
        let mut name_encryption_key = [0u8; 16];
        name_encryption_key.copy_from_slice(&enc_key_vec);

        Self {
            signing_key,
            qr_url,
            advertising_token,
            name_encryption_key,
        }
    }

    /// Sign the 32-byte UKEY2 auth token using raw ECDSA (r || s, 64 bytes).
    pub fn sign_auth_token(&self, auth_token: &[u8]) -> Vec<u8> {
        let sig: Signature = self.signing_key.sign(auth_token);
        sig.to_bytes().to_vec()
    }

    /// Decrypt an AES-128-GCM encrypted hidden receiver device name (12B nonce + ciphertext + 16B tag).
    pub fn decrypt_receiver_name(&self, sealed: &[u8]) -> Option<String> {
        if sealed.len() < 12 + 16 {
            return None;
        }
        let (nonce_bytes, ct) = sealed.split_at(12);
        let cipher = Aes128Gcm::new_from_slice(&self.name_encryption_key).ok()?;
        let pt = cipher
            .decrypt(
                Nonce::from_slice(nonce_bytes),
                Payload {
                    msg: ct,
                    aad: &self.advertising_token,
                },
            )
            .ok()?;
        String::from_utf8(pt).ok()
    }

    pub fn advertising_token_hex(&self) -> String {
        hex_encode(&self.advertising_token)
    }
}

/// Parsed Quick Share QR code scanned/pasted on the receiving Mac.
#[derive(Debug, Clone)]
pub struct QuickShareQrCode {
    pub raw_url: String,
    pub sender_public_key: VerifyingKey,
    pub advertising_token: Vec<u8>,
    auth_key: [u8; 16],
    pub peer_fingerprint: String,
}

impl QuickShareQrCode {
    pub fn parse(input: &str) -> Result<Self> {
        let trimmed = input.trim();
        if trimmed.len() >= 512 {
            return Err(QspError::Protocol("QR code URL is too long".into()));
        }
        let url = Url::parse(trimmed)
            .map_err(|_| QspError::Protocol("This is not a valid Quick Share QR URL.".into()))?;
        if url.scheme() != "https" {
            return Err(QspError::Protocol("This is not a Quick Share QR code.".into()));
        }
        let host = url.host_str().unwrap_or_default();
        if host != "quickshare.google" && host != "www.quickshare.google" {
            return Err(QspError::Protocol("This is not a Quick Share QR code.".into()));
        }
        if url.path() != "/qrcode" && url.path() != "/qrcode/" {
            return Err(QspError::Protocol("This is not a Quick Share QR code.".into()));
        }

        let mut keys: Vec<String> = Vec::new();
        if let Some(frag) = url.fragment() {
            for (k, v) in url::form_urlencoded::parse(frag.as_bytes()) {
                if k == "key" {
                    keys.push(v.into_owned());
                }
            }
        }
        for (k, v) in url.query_pairs() {
            if k == "key" {
                keys.push(v.into_owned());
            }
        }
        if keys.len() != 1 {
            return Err(QspError::Protocol("QR code is missing key parameter.".into()));
        }
        let encoded = &keys[0];
        if encoded.len() != 47 {
            return Err(QspError::Protocol(
                "This Quick Share code is invalid or unsupported.".into(),
            ));
        }
        let data = URL_SAFE_NO_PAD
            .decode(encoded.as_bytes())
            .map_err(|_| QspError::Protocol("Invalid base64url key in QR code.".into()))?;
        if data.len() != 35 || data[0] != 0 || data[1] != 0 || (data[2] != 2 && data[2] != 3) {
            return Err(QspError::Protocol(
                "This Quick Share code has an unsupported key version.".into(),
            ));
        }

        let sender_public_key = VerifyingKey::from_sec1_bytes(&data[2..])
            .map_err(|_| QspError::Protocol("Invalid ECDSA key in QR code.".into()))?;

        let auth_key_vec = hkdf_sha256(&[], &data, b"authKey", 16);
        let mut auth_key = [0u8; 16];
        auth_key.copy_from_slice(&auth_key_vec);

        let advertising_token = hkdf_sha256(&[], &data, b"advertisingContext", 16);

        let raw_pk = sender_public_key.to_encoded_point(false);
        // Match raw x||y representation hash for stable peer fingerprint
        let mut xy = Vec::with_capacity(64);
        if let (Some(x), Some(y)) = (raw_pk.x(), raw_pk.y()) {
            xy.extend_from_slice(x.as_slice());
            xy.extend_from_slice(y.as_slice());
        }
        let fp = Sha256::digest(&xy);
        let peer_fingerprint = format!("qr:{}", hex_encode(&fp[..16]));

        Ok(Self {
            raw_url: trimmed.to_string(),
            sender_public_key,
            advertising_token,
            auth_key,
            peer_fingerprint,
        })
    }

    /// HMAC-SHA256(auth_key, ukey2_auth_token)[..16] sent in receiver's PairedKeyEncryptionFrame.
    pub fn receiver_handshake_data(&self, ukey2_auth_token: &[u8]) -> Vec<u8> {
        let mut mac = <HmacSha256 as Mac>::new_from_slice(&self.auth_key).expect("16B HMAC key");
        mac.update(ukey2_auth_token);
        mac.finalize().into_bytes()[..16].to_vec()
    }

    /// Verify sender's ECDSA signature over ukey2_auth_token.
    pub fn verify_sender_proof(&self, ukey2_auth_token: &[u8], raw_sig: &[u8]) -> bool {
        let Ok(sig) = Signature::from_slice(raw_sig) else {
            return false;
        };
        self.sender_public_key.verify(ukey2_auth_token, &sig).is_ok()
    }
}
