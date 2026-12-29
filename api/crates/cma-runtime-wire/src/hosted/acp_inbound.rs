use sha2::{Digest as _, Sha256};
const PERMISSION_ID_DOMAIN: &[u8] = b"chrono-hosted-permission-v1\0";
// formal: blocked — Encode the exact domain, field order, lengths and tags used by this wire digest. | wire encoding | Encoding, arithmetic and the library digest boundary have no complete checked contract.
pub fn permission_id(locator: &crate::PermissionLocator) -> String {
    let mut digest = Sha256::new();
    digest.update(PERMISSION_ID_DOMAIN);
    digest.update(locator.as_str().as_bytes());
    hex(&digest.finalize())
}
// formal: blocked — Encode the exact domain, field order, lengths and tags used by this wire digest. | wire encoding | Encoding, arithmetic and the library digest boundary have no complete checked contract.
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(char::from(DIGITS[usize::from(byte >> 4)]));
        encoded.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    encoded
}
