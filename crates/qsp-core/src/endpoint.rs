use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::rngs::OsRng;
use rand::RngCore;

use crate::types::DeviceType;

pub const MDNS_SERVICE_TYPE: &str = "_FC9F5ED42C8A._tcp.local.";
const SERVICE_ID_BYTES: [u8; 3] = [0xFC, 0x9F, 0x5E];

#[derive(Debug, Clone)]
pub struct EndpointInfo {
    pub name: Option<String>,
    pub device_type: DeviceType,
    pub qr_code_data: Option<Vec<u8>>,
    pub vendor_id: Option<u8>,
}

impl EndpointInfo {
    pub fn new(name: impl Into<String>, device_type: DeviceType, qr_code_data: Option<Vec<u8>>) -> Self {
        Self {
            name: Some(name.into()),
            device_type,
            qr_code_data,
            vendor_id: None,
        }
    }

    pub fn serialize(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64);
        // Bitfield: version (3b=0) | visibility (1b: 0=visible, 1=hidden) | device_type (3b) | reserved (1b=0)
        // Reference sets: (device_type << 1) | (qr_code_data.is_some() ? 0x20 : 0x00)
        let first_byte = ((self.device_type.to_raw() & 0x07) << 1)
            | if self.qr_code_data.is_some() { 0x20 } else { 0x00 };
        out.push(first_byte);

        // 16 random bytes (2B salt + 14B encrypted metadata key)
        let mut rand16 = [0u8; 16];
        OsRng.fill_bytes(&mut rand16);
        out.extend_from_slice(&rand16);

        let default_name = if cfg!(target_os = "macos") {
            "Mac"
        } else if cfg!(target_os = "windows") {
            "PC"
        } else if cfg!(target_os = "ios") {
            "iPhone"
        } else {
            "Computer"
        };
        let name_str = self.name.as_deref().unwrap_or(default_name);
        let mut name_bytes = name_str.as_bytes();
        if name_bytes.len() > 255 {
            // Trim safely at UTF-8 boundary
            let mut end = 255;
            while end > 0 && !name_str.is_char_boundary(end) {
                end -= 1;
            }
            name_bytes = &name_bytes[..end];
        }
        out.push(name_bytes.len() as u8);
        out.extend_from_slice(name_bytes);

        if let Some(qr) = &self.qr_code_data {
            if qr.len() <= 255 {
                out.push(1);
                out.push(qr.len() as u8);
                out.extend_from_slice(qr);
            }
        }
        if let Some(vid) = self.vendor_id {
            out.push(2);
            out.push(1);
            out.push(vid);
        }
        out
    }

    pub fn parse(data: &[u8]) -> Option<Self> {
        // 1 flag byte + 16 salt/metadata-key bytes; a hidden-name payload is exactly 17 bytes.
        if data.len() < 17 {
            return None;
        }
        let has_name = (data[0] & 0x10) == 0;
        let device_type = DeviceType::from_raw((data[0] & 0x0E) >> 1);

        let mut offset = 17usize;
        let name = match (has_name, data.get(offset)) {
            (true, Some(&len_byte)) => {
                let name_len = len_byte as usize;
                offset += 1;
                let end = offset.checked_add(name_len)?;
                if end > data.len() {
                    return None;
                }
                let s = String::from_utf8(data[offset..end].to_vec()).ok()?;
                offset = end;
                Some(s)
            }
            // Hidden name, or visible flag but no name-length byte: treat as no name.
            _ => None,
        };

        let mut qr_code_data = None;
        let mut vendor_id = None;
        while offset + 2 <= data.len() {
            let t = data[offset];
            let len = data[offset + 1] as usize;
            offset += 2;
            if offset + len > data.len() {
                break;
            }
            match t {
                1 => qr_code_data = Some(data[offset..offset + len].to_vec()),
                2 if len >= 1 => vendor_id = Some(data[offset]),
                _ => {}
            }
            offset += len;
        }

        Some(Self {
            name,
            device_type,
            qr_code_data,
            vendor_id,
        })
    }

    pub fn encode_txt_n(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.serialize())
    }

    pub fn decode_txt_n(encoded: &str) -> Option<Self> {
        let raw = URL_SAFE_NO_PAD
            .decode(encoded.trim().trim_end_matches('='))
            .ok()?;
        Self::parse(&raw)
    }
}

pub fn generate_endpoint_id() -> [u8; 4] {
    const ALPHANUM: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let mut id = [0u8; 4];
    let mut rng = [0u8; 4];
    OsRng.fill_bytes(&mut rng);
    for (i, b) in rng.into_iter().enumerate() {
        id[i] = ALPHANUM[(b as usize) % ALPHANUM.len()];
    }
    id
}

/// Build the 10-byte mDNS service instance name encoded in URL-safe base64 without padding:
/// `[0x23, ep[0..4], 0xFC, 0x9F, 0x5E, 0x00, 0x00]`.
pub fn format_mdns_instance_name(endpoint_id: &[u8; 4]) -> String {
    let mut raw = [0u8; 10];
    raw[0] = 0x23;
    raw[1..5].copy_from_slice(endpoint_id);
    raw[5..8].copy_from_slice(&SERVICE_ID_BYTES);
    raw[8] = 0x00;
    raw[9] = 0x00;
    URL_SAFE_NO_PAD.encode(raw)
}

/// Parse an mDNS instance name back to its 4-byte endpoint ID if valid.
pub fn parse_mdns_endpoint_id(instance_name: &str) -> Option<String> {
    let short = instance_name
        .split('.')
        .next()
        .unwrap_or(instance_name)
        .trim_end_matches('=');
    let raw = URL_SAFE_NO_PAD.decode(short).ok()?;
    if raw.len() >= 8 && raw[0] == 0x23 && raw[5..8] == SERVICE_ID_BYTES {
        String::from_utf8(raw[1..5].to_vec()).ok()
    } else {
        Some(short.to_string())
    }
}
