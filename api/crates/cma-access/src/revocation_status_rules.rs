//! Read plans for revocation status projection.
use crate::{
    revocations::{
        ExecutionError, ExecutionResult, FrozenRevocation, MAX_PAGE_MEMBERS, next_retained_ordinal,
    },
    rules::{
        PageAction, RevocationRefresh, revocation_page, revocation_refresh, same_frozen_revocation,
    },
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revocation_status_rules_spec.rs");

// Rule — Request the original cursor and bounded page whenever a frozen
// member or effect still remains. A cursor at the bound ends the scan.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures next_revocation_page_result(after, total, out)))]
pub fn next_revocation_page(after: u32, total: u32) -> Option<(u32, u32)> {
    if after < total {
        Some((after, MAX_PAGE_MEMBERS))
    } else {
        None
    }
}

// Rule — An empty member page ends the scan only after all remaining
// frozen ordinals have been erased. A nonempty page must fit the page bound.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures member_revocation_page_result(
    size, cursor, total, erased@, out,
)))]
pub fn member_revocation_page(size: usize, cursor: u32, total: u32, erased: &[u32]) -> PageAction {
    let retained_remaining = size != 0 || next_retained_ordinal(cursor, total, erased).is_some();
    revocation_page(size, retained_remaining)
}

// Rule — A required effect read must return a nonempty page within the page limit.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures required_effect_page_result(size, out)))]
pub fn require_effect_page(size: usize) -> ExecutionResult<()> {
    if size == 0 || size > MAX_PAGE_MEMBERS as usize {
        Err(ExecutionError::Corrupt)
    } else {
        Ok(())
    }
}

/// The complete borrowed intent for a frozen revocation. The carrier codec
/// projects the original values; the status rule derives their equality.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RevocationIntentView<'a> {
    pub selector: (u8, &'a str),
    pub owner: (u8, &'a str),
    pub actor_kind: u8,
    pub actor_fields: [Option<&'a str>; 5],
    pub key_sha256: &'a str,
    pub change_kind: u8,
    pub change_fields: [Option<&'a str>; 3],
    pub change_mode: Option<u8>,
    pub audience_kind: Option<u8>,
    pub audience_org: Option<&'a str>,
    pub audience_users: Vec<&'a str>,
    pub expected_share_revision: u64,
    pub sandbox_id: &'a str,
    pub sandbox_created_at: &'a str,
    pub ancestry: &'a str,
    pub original_policy_revision: u64,
    pub proposed_id: &'a str,
    pub requested_at: &'a str,
    pub fingerprint: &'a str,
}

// Rule — Text fields retain exact presence, values, order and cardinality,
// including an ordered audience with duplicate entries.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures same_intent_texts_rule(before@, after@, out)))]
pub fn same_intent_texts(before: &[Option<&str>], after: &[Option<&str>]) -> bool {
    if before.len() != after.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            before@.len() == after@.len(),
            index <= before@.len(),
            equal_intent_text_prefix(before@, after@, index as int),
        decreases before@.len() - index
    ))]
    while index < before.len() {
        let same = match (before[index], after[index]) {
            (None, None) => true,
            (Some(before), Some(after)) => before == after,
            _ => false,
        };
        if !same {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Every frozen intent field must agree before the operation can
// reuse a projection or retry it for an expanded erased-member set.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures same_revocation_intent_rule(before, after, out)))]
pub fn same_revocation_intent(
    before: &RevocationIntentView<'_>,
    after: &RevocationIntentView<'_>,
) -> bool {
    before.selector.0 == after.selector.0
        && before.selector.1 == after.selector.1
        && before.owner.0 == after.owner.0
        && before.owner.1 == after.owner.1
        && before.actor_kind == after.actor_kind
        && same_intent_texts(&before.actor_fields, &after.actor_fields)
        && before.key_sha256 == after.key_sha256
        && before.change_kind == after.change_kind
        && same_intent_texts(&before.change_fields, &after.change_fields)
        && before.change_mode == after.change_mode
        && before.audience_kind == after.audience_kind
        && same_intent_texts(&[before.audience_org], &[after.audience_org])
        && same_intent_audience(&before.audience_users, &after.audience_users)
        && before.expected_share_revision == after.expected_share_revision
        && before.sandbox_id == after.sandbox_id
        && before.sandbox_created_at == after.sandbox_created_at
        && before.ancestry == after.ancestry
        && before.original_policy_revision == after.original_policy_revision
        && before.proposed_id == after.proposed_id
        && before.requested_at == after.requested_at
        && before.fingerprint == after.fingerprint
}

// Rule — A user audience is the same stored list only when both sides have
// the same length and each position names exactly the same user.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures same_intent_audience_rule(before@, after@, out)))]
pub fn same_intent_audience(before: &[&str], after: &[&str]) -> bool {
    if before.len() != after.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            before@.len() == after@.len(),
            index <= before@.len(),
            equal_intent_audience_prefix(before@, after@, index as int),
        decreases before@.len() - index
    ))]
    while index < before.len() {
        if before[index] != after[index] {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Only the same frozen operation can reuse a projection or retry it
// after a strict enlargement of its erased-member set.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures qualified_revocation_refresh_rule(
    before, after, before_erased@, after_erased@, out
)))]
pub fn qualified_revocation_refresh(
    before: &FrozenRevocation<'_, RevocationIntentView<'_>>,
    after: &FrozenRevocation<'_, RevocationIntentView<'_>>,
    before_erased: &[u32],
    after_erased: &[u32],
) -> RevocationRefresh {
    if same_frozen_revocation(before, after)
        && same_revocation_intent(&before.intent, &after.intent)
    {
        revocation_refresh(before_erased, after_erased)
    } else {
        RevocationRefresh::Mismatch
    }
}
