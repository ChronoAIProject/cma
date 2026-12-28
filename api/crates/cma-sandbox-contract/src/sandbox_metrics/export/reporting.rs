#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reporting_spec.rs");

// Rule — A strict export admits the reporting result exactly when no name is ambiguous.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == export_strict_rule(ambiguous_count)))]
pub fn admit_strict(ambiguous_count: usize) -> bool {
    ambiguous_count == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NameAction {
    Insert,
    Withhold,
    KeepWithheld,
}

// Rule — A first clean series is reportable, but a conflict or repeated name permanently withholds it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_name_rule(withheld, present, clean, result)))]
pub fn report_name(withheld: bool, present: bool, clean: bool) -> NameAction {
    if withheld {
        NameAction::KeepWithheld
    } else if present || !clean {
        NameAction::Withhold
    } else {
        NameAction::Insert
    }
}
