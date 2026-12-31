//! Policy for documented provider credential ownership on Bot key issuance.

use cma_types::resource_access::ResourceOwner;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bot_key_rules_spec.rs");

// NyxID crates/nyxid-api/src/wire.rs CredentialSourceResponse defines personal, org, org_id and allowed.
// Rule — A Bot key uses a personal service for a person, or an enabled service of the same organization.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures provider_bot_owner_rule(owner, kind, organization, allowed, matches),
))]
pub fn provider_bot_owner_matches(
    owner: &ResourceOwner,
    kind: Option<&str>,
    organization: Option<&str>,
    allowed: Option<bool>,
) -> bool {
    match owner {
        ResourceOwner::Person { .. } => kind == Some("personal"),
        ResourceOwner::Organization { subject } => {
            kind == Some("org") && organization == Some(subject.as_str()) && allowed != Some(false)
        }
    }
}

/// A service with the fields observed in a single provider listing row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BotServiceView<'a> {
    pub id: &'a str,
    pub slug: Option<&'a str>,
    pub active: bool,
    pub kind: Option<&'a str>,
    pub organization: Option<&'a str>,
    pub allowed: Option<bool>,
}

// Rule — A Bot grant needs a request and a complete provider listing within the supported limit.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures bot_service_listing_rule(requested, count, total, accepted),
))]
pub fn bot_service_listing(requested: usize, count: usize, total: Option<usize>) -> bool {
    requested > 0
        && count <= 1000
        && match total {
            Some(total) => total == count,
            None => true,
        }
}

// Rule — Match the original ID or slug within the provider rows belonging to the requested owner.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures bot_service_matches_rule(owner, requested, row, matches),
))]
pub fn bot_service_matches(
    owner: &ResourceOwner,
    requested: &str,
    row: &BotServiceView<'_>,
) -> bool {
    provider_bot_owner_matches(owner, row.kind, row.organization, row.allowed)
        && (row.id == requested || row.slug == Some(requested))
}

// Rule — Only a unique live provider row with a usable ID may grant the service.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bot_service_selection_rule(owner, requested, rows@, result),
))]
pub fn bot_service_selection<'a>(
    owner: &ResourceOwner,
    requested: &str,
    rows: &[BotServiceView<'a>],
) -> Option<&'a str> {
    let mut selected: Option<usize> = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= rows.len(),
            selected matches Some(previous) ==> previous < index
                && bot_row_matches(owner, requested, &rows@[previous as int]),
            forall|i: int| 0 <= i < index && bot_row_matches(owner, requested, #[trigger] &rows@[i])
                ==> selected == Some(i as usize),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        if bot_service_matches(owner, requested, &rows[index]) {
            if selected.is_some() {
                return None;
            }
            selected = Some(index);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        if selected.is_none() {
            assert forall|i: int| !eligible_bot_row(owner, requested, rows@, i) by {
                if eligible_bot_row(owner, requested, rows@, i) {
                    assert(bot_row_matches(owner, requested, &rows@[i]));
                }
            }
        }
    }
    let row = &rows[selected?];
    if row.active && crate::rules::valid_provider_key_id(row.id) {
        Some(row.id)
    } else {
        None
    }
}

// Rule — A normalized provider grant ID must contain at least one nonzero hex digit.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures provider_grant_identifier_rule(bytes@, accepted),
))]
pub fn provider_grant_identifier(bytes: &[u8]) -> bool {
    bytes.iter().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(matches: bool =>
            ensures matches == nonzero_grant_hex(*byte),
        ))]
        |byte: &u8| -> bool { *byte != b'0' && byte.is_ascii_hexdigit() },
    )
}

// Rule — Accept only the first exact occurrence of each normalized provider grant ID.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures provider_grant_id_unseen_rule(id, previous@, accepted),
))]
pub fn provider_grant_id_unseen(id: &str, previous: &[&str]) -> bool {
    !previous.iter().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(matches: bool =>
            ensures matches == (id@ == observed@),
        ))]
        |observed: &&str| -> bool { *observed == id },
    )
}
