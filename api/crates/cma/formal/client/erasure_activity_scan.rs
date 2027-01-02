use cma::store::account_erasure::activity_scan_rules::{
    activity_actor_indexes, activity_has_actor, activity_matching_subjects, activity_page_attribution, activity_page_end,
    activity_policy_effect, activity_read_plan, ActivityColumn, ActivityEvidence, ActivityPageEnd,
    ActivityPolicyEffect, ActivityPolicyOwner, ActivityTail,
};
use vstd::prelude::*;

verus! {

fn activity_seek_compares_the_later_key_under_all_earlier_equalities() {
    let plan = activity_read_plan();
    let ghost first = plan.seek@[0].equal@ =~= seq![None, None]
        && plan.seek@[0].next is Actor && plan.seek@[0].compare@ == "$gt"@;
    let ghost second = plan.seek@[1].equal@ =~= seq![Some(ActivityColumn::Actor), None]
        && plan.seek@[1].next is RecordedAt && plan.seek@[1].compare@ == "$lt"@;
    let ghost third = plan.seek@[2].equal@ =~= seq![Some(ActivityColumn::Actor), Some(ActivityColumn::RecordedAt)]
        && plan.seek@[2].next is Identity && plan.seek@[2].compare@ == "$lt"@;
    assert(plan.activity@ == "activity"@ && plan.policies@ == "resource_policies"@ && plan.actor@ == "record.actor"@ && plan.recorded_at@ == "recorded_at"@ && plan.id@ == "_id"@ && plan.actor_sort == 1 && plan.tail_sort == -1 && first && second && third); // checks erasure_activity_read_rule with activity_seek_compares_the_later_key_under_all_earlier_equalities in store::account_erasure::context::history::activity::activity_query_matches_the_full_three_key_position
}

fn activity_keeps_the_first_and_last_matching_subjects() {
    let actors: &[&str] = &["other", "member", "auditor"];
    let subjects: &[&str] = &["member", "bystander", "auditor"];
    assert(actors@.len() == 3 && subjects@.len() == 3);
    assert(activity_has_actor(actors@, subjects@[0])) by {
        assert(actors@[1]@ == subjects@[0]@);
    }
    assert(activity_has_actor(actors@, subjects@[2])) by {
        assert(actors@[2]@ == subjects@[2]@);
    }
    assert forall |i: int| 0 <= i < actors@.len() implies #[trigger] actors@[i]@ != subjects@[1]@ by {};
    let matches = activity_actor_indexes(actors, subjects);
    let empty = activity_actor_indexes(&[], subjects);
    reveal_with_fuel(activity_matching_subjects, 5);
    assert(matches@ =~= seq![0usize, 2usize] && empty@.len() == 0); // checks erasure_activity_actor_rule with activity_keeps_the_first_and_last_matching_subjects in store::account_erasure::context::history::activity::activity_attribution_keeps_every_matching_context
}

fn activity_page_attribution_keeps_the_first_and_last_rows() {
    let mut rows = Vec::new();
    rows.push(ActivityEvidence { target: Some("same"), actors: Vec::new() });
    rows.push(ActivityEvidence { target: None, actors: Vec::new() });
    rows.push(ActivityEvidence { target: Some("same"), actors: Vec::new() });
    let attributed = activity_page_attribution(rows.as_slice(), &[]);
    let ghost first = attributed@[0] matches Some((root, indexes)) && root@ == "same"@ && indexes@.len() == 0;
    let ghost last = attributed@[2] matches Some((root, indexes)) && root@ == "same"@ && indexes@.len() == 0;
    reveal_with_fuel(activity_matching_subjects, 2);
    assert(attributed@.len() == 3 && first && attributed@[1] is None && last); // checks erasure_activity_page_rule with activity_page_attribution_keeps_the_first_and_last_rows in store::account_erasure::context::history::activity::activity_page_keeps_attribution_from_both_ends_including_repeated_targets
}

fn activity_protects_only_the_root_of_a_decoded_organization_policy() {
    let person = activity_policy_effect(Some("person-root"), ActivityPolicyOwner::Person);
    let missing = activity_policy_effect(None, ActivityPolicyOwner::Organization);
    let organization = activity_policy_effect(Some("org-root"), ActivityPolicyOwner::Organization);
    let ghost exact_root = organization matches ActivityPolicyEffect::Protect(root) && root@ == "org-root"@;
    assert(person is Ignore && missing is MissingIdentity && exact_root); // checks erasure_activity_policy_rule with activity_protects_only_the_root_of_a_decoded_organization_policy in store::account_erasure::context::history::activity::activity_policy_requires_the_decoded_organization_and_scalar_identity
}

fn activity_full_page_requires_every_component_of_the_original_position() {
    let clock = 23u32;
    let key = 17u32;
    let short = activity_page_end::<u32>(499, 500, None);
    let absent = activity_page_end::<u32>(500, 500, None);
    let no_actor = activity_page_end(500, 500, Some(ActivityTail { actor: None, timestamp: Some(&clock), id: Some(&key) }));
    let no_id = activity_page_end(500, 500, Some(ActivityTail { actor: Some("member"), timestamp: Some(&clock), id: None }));
    let full = activity_page_end(500, 500, Some(ActivityTail { actor: Some("member"), timestamp: Some(&clock), id: Some(&key) }));
    let ghost bad_position = no_id matches ActivityPageEnd::InvalidPosition(actor) && actor@ == "member"@;
    let ghost exact_position = full matches ActivityPageEnd::Continue(actor, at, id)
        && actor@ == "member"@ && *at == 23u32 && *id == 17u32;
    assert(short is End && absent is MissingRow && no_actor is MissingActor && bad_position && exact_position); // checks erasure_activity_cursor_rule with activity_full_page_requires_every_component_of_the_original_position in store::account_erasure::context::history::activity::activity_cursor_keeps_the_original_actor_timestamp_and_identity
}

}
