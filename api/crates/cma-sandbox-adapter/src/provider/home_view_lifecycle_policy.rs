#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_view_lifecycle_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeViewSourceCheck {
    ConfirmSource,
    SameBinding,
    ChangedBinding,
}

#[cfg_attr(verus_keep_ghost, verus_spec(check => ensures home_view_source_check_rule(prior, observed, check)))]
pub fn home_view_source_check(prior: Option<&str>, observed: Option<&str>) -> HomeViewSourceCheck {
    if prior.is_none() {
        HomeViewSourceCheck::ConfirmSource
    } else if prior == observed {
        HomeViewSourceCheck::SameBinding
    } else {
        HomeViewSourceCheck::ChangedBinding
    }
}
