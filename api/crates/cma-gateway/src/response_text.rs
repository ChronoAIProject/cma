#[cfg(not(verus_keep_ghost))]
use serde_json::Value;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("response_text_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_REPLY_BYTES: usize = 32 * 1024;

/// Select the public text to deliver after an Agent response becomes terminal.
#[cfg(not(verus_keep_ghost))]
// formal: blocked — JSON array observation, ordered joining, and fallback or prefix conversion have no combined proof. | continuation_uses_only_exact_public_tags_in_fragment_order
pub fn response_text(response: &Value) -> String {
    let mut fragments = Vec::new();
    if let Some(output) = response["output"].as_array() {
        for item in output {
            if !matches_reply_tag(item["type"].as_str(), "message") {
                continue;
            }
            if let Some(content) = item["content"].as_array() {
                for part in content {
                    if !matches_reply_tag(part["type"].as_str(), "output_text") {
                        continue;
                    }
                    if let Some(text) = part["text"].as_str() {
                        fragments.push(text);
                    }
                }
            }
        }
    }
    let text = fragments.join("\n\n");
    match reply_prefix_end(text.as_bytes()) {
        Some(end) => text[..end].into(),
        None => "You are signed in. I couldn't finish the follow-up request; please send another message to continue.".into(),
    }
}

// Rule — Include a part only when its observed string tag equals the required tag exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == reply_tag_rule(observed, required)))]
pub fn matches_reply_tag(observed: Option<&str>, required: &str) -> bool {
    match observed {
        Some(tag) => tag == required,
        None => false,
    }
}

// Rule — Choose the fallback only for an empty join. Otherwise return the largest UTF-8 prefix end at or below 32 KiB.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reply_prefix_rule(bytes@, result)))]
pub fn reply_prefix_end(bytes: &[u8]) -> Option<usize> {
    if bytes.is_empty() {
        return None;
    }
    if bytes.len() <= MAX_REPLY_BYTES {
        return Some(bytes.len());
    }

    let mut end = MAX_REPLY_BYTES;
    // On UTF-8 input, an interior byte of a character is in 0x80..0xc0.
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant end <= 32_768 < bytes.len(),
            forall |index: int| end < index <= 32_768 ==> !reply_character_boundary(bytes@, index),
        decreases end
    ))]
    while end > 0 && (128..192).contains(&bytes[end]) {
        end -= 1;
    }
    Some(end)
}
