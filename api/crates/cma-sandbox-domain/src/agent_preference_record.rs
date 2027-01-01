//! The Agent title is shared by creation, preferences and stored records.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_preference_record_spec.rs");

/// A name must already be trimmed. Count Unicode scalars, independent of UTF-8 width.
// Rule — Accept exactly 1 to 64 Unicode scalars with no controls or leading or trailing whitespace.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures valid_title_rule(title@, valid)))]
pub fn valid_title(title: &str) -> bool {
    let mut chars = title.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    !first.is_whitespace()
        && !chars.next_back().unwrap_or(first).is_whitespace()
        && title.chars().count() <= 64
        && !title.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control ==
                ((c as u32) < 32 || 127 <= (c as u32) < 160)))]
            |c: char| matches!(c, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}'),
        )
}
