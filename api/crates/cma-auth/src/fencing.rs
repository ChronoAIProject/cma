//! Validation of the counters that fence retained authentication writes.

use cma_types::StoreError;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("fencing_spec.rs");

/// One retained refresh lease, after reading its text and clock values.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RefreshLeaseFacts {
    pub holder_has_text: bool,
    pub after_epoch: bool,
    pub has_tokens: bool,
}

/// The portions of a subject record used to authorize its persisted revisions.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SubjectFencing {
    pub incarnation_has_text: bool,
    pub revision: u64,
    pub token_generation: u64,
    pub refresh_lease: Option<RefreshLeaseFacts>,
}

// Rule — Preserve the retained counters and lease, checking the exact incarnation, holder and epoch observation.
#[cfg_attr(verus_keep_ghost, verus_spec(facts =>
    ensures subject_fencing_projection_rule(incarnation, revision, token_generation, lease, has_tokens, facts),
))]
pub fn observe_subject_fencing(
    incarnation: &str,
    revision: u64,
    token_generation: u64,
    lease: Option<(&str, Option<(u64, u32)>)>,
    has_tokens: bool,
) -> SubjectFencing {
    let refresh_lease = match lease {
        Some((holder, since_epoch)) => Some(RefreshLeaseFacts {
            holder_has_text: cma_types::nonblank(holder),
            after_epoch: matches!(since_epoch, Some((seconds, nanos)) if seconds > 0 || nanos > 0),
            has_tokens,
        }),
        None => None,
    };
    SubjectFencing {
        incarnation_has_text: cma_types::nonblank(incarnation),
        revision,
        token_generation,
        refresh_lease,
    }
}

impl SubjectFencing {
    // Rule — Accept only an identified incarnation with positive, ordered, representable counters and valid refresh custody.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subject_fencing_rule(self, result)))]
    pub fn validate(&self) -> Result<(), StoreError> {
        let lease_invalid = match self.refresh_lease {
            Some(lease) => !lease.holder_has_text || !lease.after_epoch || !lease.has_tokens,
            None => false,
        };
        if !self.incarnation_has_text
            || self.revision == 0
            || self.revision > i64::MAX as u64
            || self.token_generation == 0
            || self.token_generation > self.revision
            || lease_invalid
        {
            return Err(StoreError::Malformed(
                "subject auth fencing is invalid".to_string(),
            ));
        }
        Ok(())
    }

    // Rule — Keep the record valid, refuse exhausted counters, and accept only the immediate next revision in that order.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subject_replacement_rule(self, expected_revision, result)))]
    pub fn validate_replacement(&self, expected_revision: u64) -> Result<(), StoreError> {
        self.validate()?;
        if self.revision != next_auth_counter(expected_revision)? {
            return Err(StoreError::Malformed(
                "subject auth revision must advance once".to_string(),
            ));
        }
        Ok(())
    }
}

// Rule — Return the next signed BSON counter or the exact malformed-record error on exhaustion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures counter_exhaustion_rule(value, result)))]
pub fn next_auth_counter(value: u64) -> Result<u64, StoreError> {
    match crate::rules::increment_auth_counter(value) {
        Some(next) => Ok(next),
        None => Err(StoreError::Malformed(
            "subject auth counter exhausted".to_string(),
        )),
    }
}
