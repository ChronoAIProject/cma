#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("intent_text_spec.rs");

/// Validate the exact current guidance and each entry in the retained prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures operation_guidance_rule(text, valid)))]
pub fn valid_operation_guidance(text: &str) -> bool {
    let bytes = text.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 16 * 1024
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == (*byte != 0)))]
            |byte| *byte != 0,
        )
}

/// Bound the retained guidance list and validate every original entry.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures operation_guidance_history_rule(history@, valid)))]
pub fn valid_operation_guidance_history(history: &[String]) -> bool {
    if history.len() > 8 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= history.len() <= 8,
            forall|i: int| 0 <= i < index ==> operation_guidance_text((#[trigger] history@[i])@),
        decreases history.len() - index,
    ))]
    while index < history.len() {
        if !valid_operation_guidance(history[index].as_str()) {
            return false;
        }
        index += 1;
    }
    true
}

/// A supplied working directory must be absolute, bounded and free of NULs.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures operation_directory_rule(directory, valid)))]
pub fn valid_operation_directory(directory: Option<&str>) -> bool {
    let Some(directory) = directory else {
        return true;
    };
    let bytes = directory.as_bytes();
    !bytes.is_empty()
        && bytes[0] == b'/'
        && bytes.len() <= 4096
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == (*byte != 0)))]
            |byte| *byte != 0,
        )
}
