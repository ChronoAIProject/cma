#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_OPTIONS: usize = 64;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_OPTION_BYTES: usize = 256;

use crate::{AdapterError, Result};
use agent_client_protocol_schema::v1::PermissionOption;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("permission_state_spec.rs");

// formal: core — Check the complete permission option roster and its actual UTF-8 identifier byte lengths. | protocol option and UTF-8 byte length | Read the byte length of each original option identifier reached by the complete roster rule. | hosted::permission_state::permission_option_lengths_allowed
pub fn validate(options: &[PermissionOption]) -> Result<()> {
    if !permission_option_lengths_allowed(options, |option| option.option_id.0.len()) {
        return Err(invalid());
    }
    Ok(())
}

// Rule — A permission roster fits when the original count is bounded and every original identifier fits its byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires permission_option_length_answers(options, byte_length),
    ensures permission_option_lengths_rule(options, byte_length, allowed),
))]
pub fn permission_option_lengths_allowed<'a, OptionRow, Measure>(
    options: &'a [OptionRow],
    byte_length: Measure,
) -> bool
where
    Measure: Fn(&'a OptionRow) -> usize,
{
    if options.len() > MAX_OPTIONS {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= options.len() <= MAX_OPTIONS,
            permission_option_length_answers(options, byte_length),
            forall |i: int| 0 <= i < index
                ==> #[trigger] permission_option_bytes_fit(&options@[i], byte_length),
        decreases options.len() - index,
    ))]
    while index < options.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(permission_option_length_answer(&options@[index as int], byte_length));
        }
        let length = byte_length(&options[index]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(permission_option_bytes_fit(&options@[index as int], byte_length)
                == (length <= MAX_OPTION_BYTES));
        }
        if length > MAX_OPTION_BYTES {
            return false;
        }
        index += 1;
    }
    true
}

fn invalid() -> AdapterError {
    AdapterError::Rejected("runtime permission retention shape exceeds its bounds".into())
}
