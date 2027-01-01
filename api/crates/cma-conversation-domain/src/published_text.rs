//! Release the text of an assembled message.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("published_text_spec.rs");

// Rule — Release the exact assembled text only after it was published.
#[cfg_attr(verus_keep_ghost, verus_spec(released => ensures published_text_rule(published, content, released)))]
pub fn published_text(published: bool, content: &str) -> Option<&str> {
    if published {
        Some(content)
    } else {
        None
    }
}
