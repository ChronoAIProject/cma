#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("response_rules_spec.rs");

mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    pub(super) use proof;
}
#[allow(unused_imports)]
use proof_annotations::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_REPLY_BYTES: usize = 32 * 1024;

// Rule — Include a part only when its observed string tag equals the required tag exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == reply_tag_rule(observed, required)))]
pub fn matches_text(observed: Option<&str>, required: &str) -> bool {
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

// Rule — The empty reply uses the fixed help text. Other replies preserve the greatest UTF-8 prefix within the limit.
#[cfg_attr(verus_keep_ghost, verus_spec(rendered => ensures rendered_reply_rule(text, rendered)))]
pub fn render_reply(text: &str) -> String {
    let bytes = text.as_bytes();
    match reply_prefix_end(bytes) {
        Some(end) => {
            proof! {
                encode_utf8_valid_utf8(text@);
                is_char_boundary_start_end_of_seq(bytes@);
                if end < bytes.len() {
                    is_char_boundary_iff_not_is_continuation_byte(bytes@, end as int);
                }
            }
            text.split_at(end).0.to_owned()
        }
        None => "You are signed in. I couldn't finish the follow-up request; please send another message to continue.".to_owned(),
    }
}
