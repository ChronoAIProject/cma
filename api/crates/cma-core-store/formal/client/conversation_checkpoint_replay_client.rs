use cma_core_store::conversation_checkpoint_replay::rules::*;
use vstd::prelude::*;

verus! {
    fn lease_record(update: &str, saved: Option<(&str, u64)>) {
        proof! { reveal_strlit("new"); reveal_strlit("old"); }
        let stale = saved_lease("new", Some(("old", 7u64)));
        assert(stale.is_none()); // checks checkpoint_lease_record_rule with conversation_checkpoint_replay_client::lease_record in conversation_checkpoint_replay::saved_lease_only_belongs_to_its_exact_update
        let exact = saved_lease("new", Some(("new", 7u64)));
        assert(exact == Some(7u64));
        if let Some(value) = saved_lease(update, saved) { assert(saved.is_some() && saved.unwrap().1 == value && saved.unwrap().0@ == update@); }
    }

    fn lease(fence: u64, active: bool) {
        let stale = lease_matches(Lease::LegacySettled(Some(7)), 8, false);
        assert(!stale); // checks checkpoint_lease_rule with conversation_checkpoint_replay_client::lease in conversation_checkpoint_replay::retained_lease_wins_and_legacy_replay_needs_the_original_fence
        let exact = lease_matches(Lease::LegacySettled(Some(8)), 8, false);
        assert(exact);
        let retained = lease_matches(Lease::Retained(false), 0, false);
        assert(!retained);
        if lease_matches(Lease::LegacyBlank, fence, active) { assert(fence == 0 && !active); }
    }

    fn anchor(required: bool, saved: Option<u64>, request: u64) {
        let before = anchor_allows(true, Some(7), 8);
        assert(!before); // checks checkpoint_anchor_rule with conversation_checkpoint_replay_client::anchor in conversation_checkpoint_replay::required_anchor_must_cover_the_requested_coordinate
        let exact = anchor_allows(true, Some(8), 8);
        assert(exact);
        if anchor_allows(required, saved, request) && required { assert(saved.is_some() && saved.unwrap() >= request); }
    }

    fn replay_content(saved: Option<(bool, bool, u64)>) {
        let changed = replay(Some((true, false, 7u64)));
        assert(changed == Replay::Conflict); // checks checkpoint_replay_rule with conversation_checkpoint_replay_client::replay_content in conversation_checkpoint_replay::matching_update_with_changed_content_refuses
        let exact = replay(Some((true, true, 7u64)));
        assert(exact == Replay::Exact(7u64));
        if let Replay::Exact(outcome) = replay(saved) { assert(saved == Some((true, true, outcome))); }
    }

    fn status(live: bool, capacity: bool, failed: bool) {
        let closed = status_allows(false, false, true);
        assert(!closed); // checks checkpoint_status_rule with conversation_checkpoint_replay_client::status in conversation_checkpoint_replay::only_capacity_may_replay_failed_agent
        let settled = status_allows(false, true, true);
        assert(settled);
        if status_allows(live, capacity, failed) && !live { assert(capacity && failed); }
    }

    fn turn(closed: bool, timeout: bool, after: u64, current: u64) {
        let old = turn_allows(true, false, 7, 8);
        assert(!old); // checks checkpoint_turn_rule with conversation_checkpoint_replay_client::turn in conversation_checkpoint_replay::open_timeout_and_mismatched_closed_head_refuse_replay
        let exact = turn_allows(true, true, 8, 8);
        assert(exact);
        if turn_allows(closed, timeout, after, current) { assert((closed ==> after == current) && (!closed ==> !timeout)); }
    }

    fn creation(expected: ExpectedIdentity, stored: StoredIdentity) {
        let saved = Identity {agent: "agt", created_at: "created", creation_identity: "origin", creation_fingerprint: "creation", next_fence: 5};
        let later = Identity {next_fence: 6, ..saved};
        let stale = identity_matches(ExpectedIdentity(saved), StoredIdentity(later));
        assert(!stale); // checks checkpoint_identity_rule with conversation_checkpoint_replay_client::creation in conversation_checkpoint_replay::replay_requires_the_same_agent_creation_and_next_fence
        let exact = identity_matches(ExpectedIdentity(saved), StoredIdentity(saved));
        assert(exact);
        let a = expected.0;
        let b = stored.0;
        if identity_matches(expected, stored) {
            assert(a.agent@ == b.agent@ && a.created_at@ == b.created_at@ && a.next_fence == b.next_fence);
        }
    }

}
