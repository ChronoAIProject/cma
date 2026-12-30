//! Decide the retained binding page and transactional fence outcomes.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("binding_fence_rules_spec.rs");

// Rule — Only a page limit from one to two hundred can be sent to MongoDB.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_page_limit_rule(limit, result)))]
pub fn binding_page_limit(limit: u16) -> Result<i64, &'static str> {
    if (1..=200).contains(&limit) {
        Ok(i64::from(limit))
    } else {
        Err("binding page limit must be between 1 and 200")
    }
}

// Rule — A retained parent fence authorizes readback only for exactly one matched row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_fence_match_rule(matched, result)))]
pub fn binding_fence_matched(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecoveryObservation {
    Capture,
    Keep,
    Refuse,
}

// Rule — Capture the first parent, keep equal readbacks and refuse unequal readbacks.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_observation_rule(matches_prior, result)))]
pub fn recovery_observation(matches_prior: Option<bool>) -> RecoveryObservation {
    match matches_prior {
        None => RecoveryObservation::Capture,
        Some(true) => RecoveryObservation::Keep,
        Some(false) => RecoveryObservation::Refuse,
    }
}

/// Successful startup observations required by the binding collections.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default)]
pub struct BindingSafety {
    keys: bool,
    associations: bool,
    preparations: bool,
}

impl BindingSafety {
    // Rule — Record the exact named capability while retaining all previous observations.
    #[cfg_attr(verus_keep_ghost, verus_spec(
        ensures binding_index_observation_rule(binding_safety_flags(*old(self)), name, binding_safety_flags(*final(self))),
    ))]
    pub fn observe(&mut self, name: Option<&str>) {
        use super::audit::field_matches;

        self.keys = self.keys || field_matches(name, Some("record.key_sha256_1"));
        self.associations =
            self.associations || field_matches(name, Some("binding_generation_agent"));
        self.preparations =
            self.preparations || field_matches(name, Some("binding_id_1_generation_1"));
    }

    // formal: no decision — Return the retained key-index observation.
    pub fn keys_verified(self) -> bool {
        self.keys
    }

    // formal: no decision — Return the retained association-index observation.
    pub fn associations_verified(self) -> bool {
        self.associations
    }

    // formal: no decision — Return the retained preparation-index observation.
    pub(crate) fn preparations_verified(self) -> bool {
        self.preparations
    }
}
