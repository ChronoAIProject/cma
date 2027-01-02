//! Acceptance rules for retained Home attachments and restore records.

use cma_types::resource_access::digest_valid;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_home_validation_spec.rs");

/// A failed retained-authority check supplies no evidence to the next decision.
#[cfg_attr(verus_keep_ghost, verus_spec(evidence =>
    ensures attachment_evidence_rule(observed, evidence)
))]
pub fn attachment_evidence<T, E>(observed: Result<T, E>) -> Option<T> {
    match observed {
        Ok(evidence) => Some(evidence),
        Err(_) => None,
    }
}

/// A recorded identifier has at most 512 UTF-8 bytes, no controls and no edge whitespace.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == restore_identifier_rule(value)
))]
pub fn restore_identifier(value: &str) -> bool {
    let mut characters = value.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    value.as_bytes().len() <= 512
        && !first.is_whitespace()
        && !characters.next_back().unwrap_or(first).is_whitespace()
        && !value.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures
                control == crate::home_recovery::control_character(character)))]
            |character: char| matches!(character, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}'),
        )
}

/// Preserve the original recorded identifiers, key digest and parsed times.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == restore_record_rule(
        restore, backup, operation, requester, key, requested_at, observed_at, observed, attested,
    )
))]
pub fn restore_record_valid(
    restore: &str,
    backup: &str,
    operation: &str,
    requester: &str,
    key: &str,
    requested_at: Option<u64>,
    observed_at: Option<u64>,
    observed: Option<&str>,
    attested: Option<&str>,
) -> bool {
    restore_identifier(restore)
        && restore_identifier(backup)
        && restore_identifier(operation)
        && restore_identifier(requester)
        && digest_valid(key)
        && requested_at.is_some()
        && observed_at.is_some()
        && match observed {
            Some(value) => restore_identifier(value),
            None => true,
        }
        && match attested {
            Some(value) => restore_identifier(value),
            None => true,
        }
}

/// Validate the original receipt header before considering the recorded rosters.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == restore_receipt_header_rule(inventory, home, generation, restored_to, completed_at)
))]
pub fn restore_receipt_header(
    inventory: &str,
    home: &str,
    generation: u64,
    restored_to: Option<u64>,
    completed_at: Option<u64>,
) -> bool {
    digest_valid(inventory)
        && restore_identifier(home)
        && generation != 0
        && restored_to.is_some()
        && completed_at.is_some()
}

/// Every recorded identity is well formed and occurs exactly once in its roster.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == restore_roster_rule(values@)
))]
pub fn restore_roster_valid(values: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= values.len(),
            restore_roster_prefix(values@, index as int),
        decreases values.len() - index,
    ))]
    while index < values.len() {
        let value = values[index];
        if !restore_identifier(value) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!restore_roster_rule(values@)); }
            return false;
        }
        let mut prior = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                index < values.len(),
                prior <= index,
                value == values@[index as int],
                restore_identifier_rule(value),
                restore_roster_prefix(values@, index as int),
                forall |i: int| 0 <= i < prior ==> (#[trigger] values@[i])@ != value@,
            decreases index - prior,
        ))]
        while prior < index {
            if values[prior] == value {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! { assert(!restore_roster_rule(values@)); }
                return false;
            }
            prior += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(restore_roster_prefix(values@, index + 1));
        }
        index += 1;
    }
    true
}

/// Covered and uncovered Agents are disjoint.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == restore_disjoint_rule(covered@, uncovered@)
))]
pub fn restore_coverage_disjoint(covered: &[&str], uncovered: &[&str]) -> bool {
    covered.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool =>
            ensures valid == outside_roster(*agent, uncovered@)
        ))]
        |agent| {
            uncovered.iter().all(
                #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool =>
                ensures valid == (other@ != agent@)
            ))]
                |other| other != agent,
            )
        },
    )
}

/// Superseded Homes require a named restore and a reserved positive source generation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == superseded_home_header_rule(restore, generation, high_water, superseded_at)
))]
pub fn superseded_home_header(
    restore: &str,
    generation: u64,
    high_water: u64,
    superseded_at: Option<u64>,
) -> bool {
    restore_identifier(restore)
        && generation != 0
        && generation <= high_water
        && superseded_at.is_some()
}

/// The exact old attachment must differ from the current storage and all earlier identities.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == superseded_home_authority_rule(recorded, observed, old, current, previous@)
))]
pub fn superseded_home_authority(
    recorded: &str,
    observed: &str,
    old: (Option<&str>, &str, &str),
    current: Option<(Option<&str>, &str, &str)>,
    previous: &[&str],
) -> bool {
    recorded == observed
        && match current {
            Some((scope, reference, generation)) => {
                let scope_matches = match (scope, old.0) {
                    (Some(left), Some(right)) => left == right,
                    (None, None) => true,
                    _ => false,
                };
                !scope_matches || reference != old.1 || generation != old.2
            }
            None => true,
        }
        && previous.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(distinct: bool => ensures
                distinct == ((*identity)@ != recorded@)
            ))]
            |identity| *identity != recorded,
        )
}
