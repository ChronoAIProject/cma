use sha2::{Digest, Sha256};

pub const MAX_EXTERNAL_EVENT_BYTES: usize = 1_048_576;

pub fn external_event_key(authority: &str, conversation: &str, event: &str) -> String {
    let bytes = serde_json::to_vec(&(authority, conversation, event))
        .expect("string tuple is serializable");
    format!("{:x}", Sha256::digest(bytes))
}
