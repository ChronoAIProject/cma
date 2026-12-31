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
    ::vstd::prelude::proof! {
        if selected.is_none() {
            assert forall|i: int| !eligible_bot_row(owner, requested, rows@, i) by {
                if eligible_bot_row(owner, requested, rows@, i) {
                    assert(bot_row_matches(owner, requested, &rows@[i]));
                }
            }
        }
    }
    let index = selected?;
    let row = &rows[index];
    if row.active && crate::rules::valid_provider_key_id(row.id) {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(eligible_bot_row(owner, requested, rows@, index as int));
        }
        Some(row.id)
    } else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall|i: int| !eligible_bot_row(owner, requested, rows@, i) by {
                if eligible_bot_row(owner, requested, rows@, i) {
                    assert(bot_row_matches(owner, requested, &rows@[i]));
                    assert(selected == Some(i as usize));
                }
            }
        }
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const KEY_SCOPES: &str = "proxy read";

// NyxID crates/nyxid-api/src/wire.rs ApiKeyResponse defines the issued ID, scopes and state version.
// Rule — A returned key must have a valid provider ID, nonblank material, the requested scopes and a positive revision.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures issued_key_metadata_rule(id, value, scopes, state_version, accepted),
))]
pub fn issued_key_metadata(id: &str, value: &str, scopes: &str, state_version: i64) -> bool {
    crate::rules::valid_provider_key_id(id)
        && cma_types::nonblank(value)
        && scopes == KEY_SCOPES
        && state_version > 0
}

// Rule — Both successfully normalized lists must have the same IDs in the same order.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures issued_grant_ids_rule(expected, returned, matches),
))]
pub fn issued_grant_ids_match(expected: Option<&[&str]>, returned: Option<&[&str]>) -> bool {
    let (Some(expected_ids), Some(returned_ids)) = (expected, returned) else {
        return false;
    };
    if expected_ids.len() != returned_ids.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            expected == Some(expected_ids),
            returned == Some(returned_ids),
            index <= expected_ids.len(),
            expected_ids.len() == returned_ids.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] issued_grant_ids_at(expected_ids@, returned_ids@, i),
        decreases expected_ids.len() - index,
    ))]
    while index < expected_ids.len() {
        if expected_ids[index] != returned_ids[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let unequal = index as int;
                assert(!issued_grant_ids_at(expected_ids@, returned_ids@, unequal));
                assert(exists|i: int| 0 <= i < expected_ids@.len()
                    && !#[trigger] issued_grant_ids_at(expected_ids@, returned_ids@, i));
            }
            return false;
        }
        index += 1;
    }
    true
}

// NyxID crates/nyxid-api/src/wire.rs ApiKeyResponse defines the three broad grant flags.
// Rule — An issued exact grant cannot include any broad service or node authority.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures issued_grant_flags_rule(all_services, all_nodes, auto_connected, accepted),
))]
pub fn issued_grant_is_bounded(all_services: bool, all_nodes: bool, auto_connected: bool) -> bool {
    !all_services && !all_nodes && !auto_connected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderGrantDigestFields<'a, 'b> {
    pub scopes: &'a str,
    pub id_lists: [&'b [&'a str]; 2],
    pub flags: [u8; 2],
}

// Rule — Fingerprint the scopes, service IDs, node IDs and broad flags in wire order.
#[cfg_attr(verus_keep_ghost, verus_spec(fields =>
    ensures provider_grant_digest_fields_rule(scopes, services, nodes, all_services, all_nodes, fields),
))]
pub fn provider_grant_digest_fields<'a, 'b>(
    scopes: &'a str,
    services: &'b [&'a str],
    nodes: &'b [&'a str],
    all_services: bool,
    all_nodes: bool,
) -> ProviderGrantDigestFields<'a, 'b> {
    ProviderGrantDigestFields {
        scopes,
        id_lists: [services, nodes],
        flags: [all_services as u8, all_nodes as u8],
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ApprovalService<'a> {
    pub id: &'a str,
    pub owner_id: &'a str,
    pub owner_kind: &'a str,
    pub automatic: bool,
    pub route_nodes: Option<&'a [String]>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ApprovalGrant<'a> {
    pub owned: bool,
    pub automatic: bool,
    pub nodes: &'a [String],
}

// Rule — Use the first exact connection and retain only its owner, automatic flag and route nodes.
#[cfg_attr(verus_keep_ghost, verus_spec(grant =>
    ensures approval_service_grant_rule(id, owner_id, owner_kind, rows@, grant),
))]
pub fn approval_service_grant<'a>(
    id: &str,
    owner_id: &str,
    owner_kind: &str,
    rows: &[ApprovalService<'a>],
) -> Option<ApprovalGrant<'a>> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= rows.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] rows@[i].id@ != id@,
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = &rows[index];
        if row.id == id {
            let nodes = match row.route_nodes {
                Some(nodes) => nodes,
                None => &[],
            };
            let grant = ApprovalGrant {
                owned: row.owner_id == owner_id && row.owner_kind == owner_kind,
                automatic: row.automatic,
                nodes,
            };
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(approval_first_service(rows@, id, index as int));
                assert(approval_service_grant_rule(id, owner_id, owner_kind, rows@, Some(grant)));
            }
            return Some(grant);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ApprovalKeyLimits<'a> {
    pub service_ids: &'a [String],
    pub node_ids: &'a [String],
    pub all_services: bool,
    pub all_nodes: bool,
    pub auto_connected: bool,
}

// Rule — Permit an exact service or a covered owned service, with every required node admitted.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures approval_key_coverage_rule(limits, id, grant, accepted),
))]
pub fn approval_key_covers(
    limits: &ApprovalKeyLimits<'_>,
    id: &str,
    grant: &ApprovalGrant<'_>,
) -> bool {
    let service = limits.service_ids.iter().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == (observed@ == id@)))]
        |observed: &String| -> bool { observed.as_str() == id },
    ) || (grant.owned && (limits.all_services || (limits.auto_connected && grant.automatic)));
    service && (limits.all_nodes || grant.nodes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == approval_id_present(limits.node_ids@, node@)))]
        |node: &String| -> bool {
            limits.node_ids.iter().any(
                #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == (observed@ == node@)))]
                |observed: &String| -> bool { observed.as_str() == node.as_str() },
            )
        },
    ))
}

// Rule — A configured scope has at most 1000 IDs and each is a valid provider identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures exact_scope_id_list_rule(ids@, accepted),
))]
pub fn exact_scope_id_list_allowed(ids: &[String]) -> bool {
    ids.len() <= 1000
        && ids.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool =>
            ensures valid == crate::rules::provider_key_id_rule(vstd::utf8::encode_utf8(id@)),
        ))]
            |id: &String| -> bool { crate::rules::valid_provider_key_id(id.as_str()) },
        )
}

// Rule — Collecting the exact provider IDs into a set must retain one entry for every input row.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures exact_scope_id_count_rule(rows, distinct, accepted),
))]
pub fn exact_scope_id_count(rows: usize, distinct: usize) -> bool {
    rows == distinct
}

// NyxID crates/nyxid-client/src/headers.rs AGENT_KEYS defines both established prefixes.
// Rule — A provided key uses an established prefix and a suffix of 16 to 128 identifier bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures provided_key_rule(value@, accepted),
))]
pub fn provided_key_allowed(value: &[u8]) -> bool {
    let current = [b'n', b'y', b'x', b'i', b'd', b'_', b'a', b'g', b'_'];
    let legacy = [b'n', b'y', b'x', b'_'];
    let offset = if value.starts_with(&current) {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(value@[3] == b'i'); }
        current.len()
    } else if value.starts_with(&legacy) {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(value@[3] == b'_'); }
        legacy.len()
    } else {
        return false;
    };
    let size = value.len() - offset;
    if size < 16 || size > 128 {
        return false;
    }
    let mut index = offset;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            offset <= index <= value.len(),
            (offset == current.len() && current@.is_prefix_of(value@)
                && !legacy@.is_prefix_of(value@))
            || (offset == legacy.len() && legacy@.is_prefix_of(value@)
                && !current@.is_prefix_of(value@)),
            16 <= value.len() - offset <= 128,
            forall|i: int| offset <= i < index ==> provided_key_byte(#[trigger] value@[i]),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        let byte = value[index];
        if !(byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!provided_key_byte(value@[index as int]));
                assert(!(forall|i: int| offset <= i < value@.len()
                    ==> provided_key_byte(#[trigger] value@[i])));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementReceiptView<'a> {
    pub operation: &'a str,
    pub owner: &'a str,
    pub digest: &'a str,
    pub id: &'a str,
    pub revision: i64,
    pub revoked: bool,
    pub key: Option<&'a str>,
}

// Rule — Only exact positive-revision terminal receipts release the addressed operation and owner.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures retirement_receipt_rule(receipt, operation, owner, digest, accepted),
))]
pub fn retirement_receipt_matches(
    receipt: &RetirementReceiptView<'_>,
    operation: &str,
    owner: &str,
    digest: &str,
) -> bool {
    receipt.operation == operation
        && receipt.owner == owner
        && receipt.digest == digest
        && crate::rules::valid_provider_key_id(receipt.id)
        && receipt.revision > 0
        && match (receipt.revoked, receipt.key) {
            (true, Some(key)) => crate::rules::valid_provider_key_id(key),
            (false, None) => true,
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ApprovingKeyView<'a> {
    pub id: &'a str,
    pub source: Option<(usize, Option<&'a str>)>,
    pub purpose: &'a str,
    pub active: bool,
    pub revision: u64,
    pub scopes: &'a [&'a str],
}

// Rule — An approving key must address the request, remain active and carry exact personal proxy authority.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures approving_key_identity_rule(key, requested, accepted),
))]
pub fn approving_key_identity(key: &ApprovingKeyView<'_>, requested: &str) -> bool {
    key.id == requested
        && key.source == Some((1, Some("personal")))
        && key.purpose == "general"
        && key.active
        && key.revision > 0
        && key.scopes.iter().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == (scope@ == "proxy"@)))]
            |scope: &&str| -> bool { *scope == "proxy" },
        )
}

// Rule — A declared approval expiry must parse and lie strictly after the observed current time.
#[cfg_attr(verus_keep_ghost, verus_spec(live =>
    ensures approving_key_expiry_rule(remaining, live),
))]
pub fn approving_key_expiry(remaining: Option<Option<u128>>) -> bool {
    match remaining {
        None => true,
        Some(Some(nanos)) => nanos > 0,
        Some(None) => false,
    }
}
