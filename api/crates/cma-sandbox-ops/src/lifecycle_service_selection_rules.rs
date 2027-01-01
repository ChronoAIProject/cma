//! Select the complete Agent lifecycle service roster.

use crate::lifecycle_setup_rules::SetupBehavior;
use crate::lifecycle_validation_rules::{lifecycle_service_append, lifecycle_service_limit};
use crate::outbox_claim_metadata::outbox_identity_text_valid;
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_service_selection_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleServiceError {
    Limit,
    Invalid,
}

// Rule — A requested image or skill ID is bounded nonblank text; a service ID additionally forbids Unicode control characters.
#[allow(
    clippy::needless_as_bytes,
    reason = "Use Verus's UTF-8 byte-length specification"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_text_id_rule(value, service, result)))]
pub fn lifecycle_text_id(value: &str, service: bool) -> bool {
    value.as_bytes().len() <= 256
        && if service {
            outbox_identity_text_valid(value)
        } else {
            nonblank(value)
        }
}

// Rule — Presence is a match over all already-selected service identities, with exact case and text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_service_present_rule(selected, service, result)))]
pub fn lifecycle_service_present(selected: &[&str], service: &str) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= selected.len(),
        forall|j: int| 0 <= j < i ==> (#[trigger] selected@[j])@ != service@,
        decreases selected.len() - i,
    ))]
    while i < selected.len() {
        if selected[i] == service {
            return true;
        }
        i += 1;
    }
    false
}

// Rule — Admit at most 64 valid requested IDs. Current requests retain the baseline and append each new spelling once; Legacy retains every requested occurrence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_services_rule(behavior, baseline, requested, result)))]
pub fn lifecycle_services<'a>(
    behavior: SetupBehavior,
    baseline: &[&'a str],
    requested: &[&'a str],
) -> Result<Vec<&'a str>, LifecycleServiceError> {
    if !lifecycle_service_limit(requested.len()) {
        return Err(LifecycleServiceError::Limit);
    }
    let legacy = matches!(behavior, SetupBehavior::Legacy);
    let mut selected: Vec<&'a str> = Vec::new();
    if !legacy {
        let mut i = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            i <= baseline.len(),
            selected@ == baseline@.take(i as int),
            decreases baseline.len() - i,
        ))]
        while i < baseline.len() {
            selected.push(baseline[i]);
            i += 1;
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_with_fuel(lifecycle_service_prefix, 2);
        if !legacy {
            assert(baseline@.take(baseline@.len() as int) =~= baseline@);
        }
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= requested.len() <= 64,
        forall|j: int| 0 <= j < i ==> valid_service_text(#[trigger] requested@[j]),
        selected@ == lifecycle_service_prefix(legacy, baseline@, requested@, i as nat),
        decreases requested.len() - i,
    ))]
    while i < requested.len() {
        let service = requested[i];
        if !lifecycle_text_id(service, true) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let j = i as int;
                assert(!valid_service_text(requested@[j]));
                assert(!(forall|k: int| 0 <= k < requested@.len()
                    ==> valid_service_text(#[trigger] requested@[k]))) by {
                    if forall|k: int| 0 <= k < requested@.len()
                        ==> valid_service_text(#[trigger] requested@[k])
                    {
                        assert(valid_service_text(requested@[j]));
                    }
                };
            }
            return Err(LifecycleServiceError::Invalid);
        }
        let present = lifecycle_service_present(selected.as_slice(), service);
        let append = lifecycle_service_append(legacy, present);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(lifecycle_service_prefix, 2);
            assert(lifecycle_service_prefix(legacy, baseline@, requested@, (i + 1) as nat)
                == if append { selected@.push(service) } else { selected@ });
        }
        if append {
            selected.push(service);
        }
        i += 1;
    }
    Ok(selected)
}
