#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("permission_selection_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures permission_selection_rule(selected, option, result)))]
pub fn translate_permission_selection(selected: bool, option: Option<&str>) -> &'static str {
    if selected {
        if let Some(option) = option {
            if option == "approved" {
                return "accept";
            }
            if option == "approved_for_session" {
                return "acceptForSession";
            }
            if option == "abort" || option == "denied" {
                return "decline";
            }
        }
    }
    "cancel"
}
