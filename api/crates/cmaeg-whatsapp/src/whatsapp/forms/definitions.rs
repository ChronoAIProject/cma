pub const JSON_VERSION: &str = "7.3";
pub const SCREEN: &str = "CMA_FORM";
pub const MAX_JSON_BYTES: usize = 64 * 1024;
pub const MAX_SUBMITTED_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Unavailable,
    Conflict,
    Revoked,
    Pending,
    Missing,
}

pub fn hash(value: &impl serde::Serialize) -> String {
    use sha2::{Digest, Sha256};
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(value).expect("Flow facts serialize"))
    )
}
