use cma_access::{
    revocation_status_rules::{
        member_revocation_page, next_revocation_page, qualified_revocation_refresh, require_effect_page,
        same_intent_audience,
        same_intent_texts, same_revocation_intent, RevocationIntentView,
    },
    revocations::{ExecutionError, FrozenRevocation},
    PageAction, RevocationRefresh,
};
use cma_runtime_wire::resource_execution_protocol::{Generation, RevocationKeyV1};
use vstd::prelude::*;

verus! {

pub fn check_next_revocation_page_result(after: u32, total: u32) {
    let page = next_revocation_page(after, total);
    assert(after < total ==> page == Some((after, 32))); // checks next_revocation_page_result with revocation_status_client::check_next_revocation_page_result in revocations::status_counts_only_retained_effects_without_a_terminal_outcome
    assert(after >= total ==> page.is_none());
    let last = next_revocation_page(u32::MAX - 1, u32::MAX);
    assert(last == Some(((u32::MAX - 1) as u32, 32u32)));
    let one = next_revocation_page(0, 1);
    assert(one == Some((0, 32)));
    let empty = next_revocation_page(1, 1);
    assert(empty.is_none());
}

pub fn check_member_revocation_page_result(cursor: u32, total: u32, erased: &[u32]) {
    let empty = member_revocation_page(0, cursor, total, erased);
    assert((empty is End) <==> forall |ordinal: u32| cursor < ordinal <= total ==> #[trigger] erased@.contains(ordinal)); // checks member_revocation_page_result with revocation_status_client::check_member_revocation_page_result in revocations::status_walks_retained_ordinals_through_an_erased_tail
    let suffix: &[u32] = &[3u32];
    assert(suffix@ =~= seq![3u32] && suffix@.contains(3u32) && !suffix@.contains(2u32));
    let permitted = member_revocation_page(0, 2, 3, suffix);
    let missing = member_revocation_page(0, 1, 3, suffix);
    let oversized = member_revocation_page(33, 2, 3, suffix);
    assert(permitted is End && missing is Corrupt && oversized is Corrupt);
}

pub fn check_required_effect_page_result(size: usize) {
    let actual = require_effect_page(size);
    assert((actual == Err(ExecutionError::Corrupt)) <==> (size == 0 || size > 32)); // checks required_effect_page_result with revocation_status_client::check_required_effect_page_result in revocations::status_counts_only_retained_effects_without_a_terminal_outcome
    let empty = require_effect_page(0);
    let first = require_effect_page(1);
    let full = require_effect_page(32);
    let over = require_effect_page(33);
    assert(empty == Err(ExecutionError::Corrupt));
    assert(first == Ok(()) && full == Ok(()));
    assert(over == Err(ExecutionError::Corrupt));
}

pub fn check_same_intent_texts_rule(before: &[Option<&str>], after: &[Option<&str>]) {
    let same = same_intent_texts(before, after);
    assert(same ==> before@.len() == after@.len() && forall |i: int| 0 <= i < before@.len() ==> (#[trigger] before@[i]).is_some() == after@[i].is_some()); // checks same_intent_texts_rule with revocation_status_client::check_same_intent_texts_rule in revocations::status_compares_delegation_and_the_ordered_audience
    let without: &[Option<&str>] = &[None];
    let with: &[Option<&str>] = &[Some("delegation")];
    assert(without@ =~= seq![None::<&str>] && with@ =~= seq![Some("delegation")]);
    let added = same_intent_texts(without, with);
    assert(!added);
}

pub fn check_same_intent_audience_rule(before: &[&str], after: &[&str]) {
    let same = same_intent_audience(before, after);
    assert(same ==> before@.len() == after@.len() && forall |i: int| 0 <= i < before@.len() ==> (#[trigger] before@[i])@ == after@[i]@); // checks same_intent_audience_rule with revocation_status_client::check_same_intent_audience_rule in revocations::status_compares_delegation_and_the_ordered_audience
    let ordered: &[&str] = &["a", "b", "a"];
    let reordered: &[&str] = &["a", "a", "b"];
    assert(ordered@ =~= seq!["a", "b", "a"] && reordered@ =~= seq!["a", "a", "b"]);
    let differs = same_intent_audience(ordered, reordered);
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    assert(!differs);
}

fn intent(ancestry: &str) -> (out: RevocationIntentView<'_>)
    ensures
        out.ancestry@ == ancestry@,
        out.selector == (1u8, "sandbox"),
        out.owner == (0u8, "owner"),
        out.actor_kind == 0,
        out.actor_fields@ == seq![Some("owner"), None, None, None, None],
        out.key_sha256 == "key",
        out.change_kind == 4,
        out.change_fields@ == seq![Some("share"), None, None],
        out.change_mode.is_none() && out.audience_kind.is_none() && out.audience_org.is_none(),
        out.audience_users@.len() == 0,
        out.expected_share_revision == 5,
        out.sandbox_id == "sandbox",
        out.sandbox_created_at == "created",
        out.original_policy_revision == 3,
        out.proposed_id == "proposed",
        out.requested_at == "requested",
        out.fingerprint == "fingerprint",
{
    RevocationIntentView {
        selector: (1, "sandbox"),
        owner: (0, "owner"),
        actor_kind: 0,
        actor_fields: [Some("owner"), None, None, None, None],
        key_sha256: "key",
        change_kind: 4,
        change_fields: [Some("share"), None, None],
        change_mode: None,
        audience_kind: None,
        audience_org: None,
        audience_users: Vec::new(),
        expected_share_revision: 5,
        sandbox_id: "sandbox",
        sandbox_created_at: "created",
        ancestry,
        original_policy_revision: 3,
        proposed_id: "proposed",
        requested_at: "requested",
        fingerprint: "fingerprint",
    }
}

pub fn check_same_revocation_intent_rule(
    before: &RevocationIntentView<'_>, after: &RevocationIntentView<'_>,
) {
    let same = same_revocation_intent(before, after);
    assert(same ==> before.ancestry@ == after.ancestry@); // checks same_revocation_intent_rule with revocation_status_client::check_same_revocation_intent_rule in revocations::status_rejects_changed_ancestry_with_the_same_metadata_and_erased_set
    let first = intent("a");
    let changed = intent("b");
    let identical = same_revocation_intent(&first, &first);
    let different = same_revocation_intent(&first, &changed);
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    assert(identical && !different);
}

pub fn check_qualified_revocation_refresh_rule(
    key: &RevocationKeyV1, epoch: Generation,
    before: &FrozenRevocation<'_, RevocationIntentView<'_>>,
    after: &FrozenRevocation<'_, RevocationIntentView<'_>>,
    previous: &[u32], current: &[u32],
) {
    let decision = qualified_revocation_refresh(before, after, previous, current);
    assert(before.intent.ancestry@ != after.intent.ancestry@ ==> decision is Mismatch); // checks qualified_revocation_refresh_rule with revocation_status_client::check_qualified_revocation_refresh_rule in revocations::status_rejects_changed_ancestry_with_the_same_metadata_and_erased_set

    let frozen = FrozenRevocation {
        intent: intent("a"), key, epoch, members: 3,
        frozen_at_unix_ms: 10, deadline_unix_ms: 100,
    };
    let changed = FrozenRevocation {
        intent: intent("b"), key, epoch, members: 3,
        frozen_at_unix_ms: 10, deadline_unix_ms: 100,
    };
    let erased: &[u32] = &[1u32];
    let expanded: &[u32] = &[1u32, 3u32];
    assert(erased@ =~= seq![1u32] && expanded@ =~= seq![1u32, 3u32]);
    assert(erased@.contains(1u32) && !erased@.contains(3u32));
    assert(expanded@.contains(1u32) && expanded@.contains(3u32));
    let reuse = qualified_revocation_refresh(&frozen, &frozen, erased, erased);
    let retry = qualified_revocation_refresh(&frozen, &frozen, erased, expanded);
    let mismatch = qualified_revocation_refresh(&frozen, &changed, erased, erased);
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    assert(reuse is Reuse && retry is Retry && mismatch is Mismatch);
}

}
