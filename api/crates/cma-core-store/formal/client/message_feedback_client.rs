use cma_core_store::message_feedback::rules::*;
use vstd::prelude::*;

verus! {
    fn expanded(writer_allows: bool, previous: Option<bool>) {
        let retained = feedback_expanded(false, Some(true));
        assert(retained); // checks feedback_expanded_rule with message_feedback_client::expanded in message_feedback::expanded_shape_survives_writer_admission_closure
        let old = feedback_expanded(false, Some(false));
        assert(!old);
        let allowed = feedback_expanded(true, None);
        assert(allowed);
        let actual = feedback_expanded(writer_allows, previous);
        assert(actual == (writer_allows || previous == Some(true)));
    }

    fn write_plan(id: &str, schema: i64, previous: Option<FeedbackPredecessor<u8>>) {
        let initial = feedback_write_plan("row", 1, Some(FeedbackPredecessor { version: 0, vote: 1u8 }));
        let ghost legacy = match &initial {
            FeedbackWritePlan::Replace(plan) => plan.version matches VersionFence::LegacyOrMissing { .. },
            _ => false,
        };
        assert(legacy); // checks feedback_write_plan_rule with message_feedback_client::write_plan in message_feedback::replacement_fences_the_original_vote_and_version
        assert(match &initial {
            FeedbackWritePlan::Replace(plan) => plan.id@ == "row"@ && plan.schema == 1 && plan.vote == 1u8,
            _ => false,
        });
        let later = feedback_write_plan("row", 1, Some(FeedbackPredecessor { version: 6, vote: 2u8 }));
        assert(match &later {
            FeedbackWritePlan::Replace(plan) => plan.version == VersionFence::Exact(6) && plan.vote == 2u8,
            _ => false,
        });
        let invalid = feedback_write_plan("row", 1, Some(FeedbackPredecessor { version: u64::MAX, vote: 2u8 }));
        assert(invalid is InvalidVersion);
        let empty = feedback_write_plan::<u8>("row", 1, None);
        assert(empty is Insert);
        let ghost input = previous;
        let actual = feedback_write_plan(id, schema, previous);
        if let FeedbackWritePlan::Replace(plan) = actual {
            assert(plan.id@ == id@ && plan.schema == schema);
            assert(input.is_some() && input.unwrap().vote == plan.vote);
        }
    }

    fn exact_match(matched: u64) {
        let duplicate = feedback_write_matched(2);
        assert(!duplicate); // checks feedback_write_matched_rule with message_feedback_client::exact_match in message_feedback::replacement_succeeds_only_after_one_match
        let applied = feedback_write_matched(1);
        assert(applied);
        let absent = feedback_write_matched(0);
        assert(!absent);
        let actual = feedback_write_matched(matched);
        assert(actual == (matched == 1));
    }

    fn read_scope(requested: FeedbackSubject, stored: Option<StoredFeedbackSubject>, schema: i64) {
        let input = FeedbackSubject { key: "row-a", owner: "tenant-a", agent: "agt-one", sequence: 0 };
        let foreign = StoredFeedbackSubject {
            key: "row-a", owner: "tenant-b", agent: "agt-one", sequence: 0, schema: 1,
        };
        proof! { reveal_strlit("tenant-a"); reveal_strlit("tenant-b"); }
        let rejected = feedback_read_scope(input, Some(foreign), 1);
        assert(rejected == FeedbackRead::Corrupt); // checks feedback_read_scope_rule with message_feedback_client::read_scope in message_feedback::feedback_row_matches_the_exact_requested_subject
        let exact = StoredFeedbackSubject { owner: "tenant-a", ..foreign };
        let accepted = feedback_read_scope(input, Some(exact), 1);
        assert(accepted == FeedbackRead::Accept);
        let negative = StoredFeedbackSubject { sequence: -1, ..exact };
        let refused = feedback_read_scope(input, Some(negative), 1);
        assert(refused == FeedbackRead::Corrupt);
        let absent = feedback_read_scope(input, None, 1);
        assert(absent == FeedbackRead::Missing);

        let actual = feedback_read_scope(requested, stored, schema);
        assert(actual == FeedbackRead::Accept ==> stored.is_some());
        if let Some(row) = stored {
            assert(actual == FeedbackRead::Accept ==> row.key@ == requested.key@ && row.owner@ == requested.owner@);
            assert(actual == FeedbackRead::Accept ==> row.agent@ == requested.agent@ && row.schema == schema);
            assert(actual == FeedbackRead::Accept ==> row.sequence as int == requested.sequence as int);
        }
    }

    fn list_query(owner: &str, agent: &str, after: u64, through: u64, limit: u16) {
        let bounded = feedback_list_query("tenant", "agt-one", 3, 7, 20);
        assert(bounded.after_operator@ == "$gt"@); // checks feedback_list_query_rule with message_feedback_client::list_query in message_feedback::feedback_list_preserves_exclusive_after_and_inclusive_through
        assert(bounded.through_operator@ == "$lte"@);
        assert(bounded.after == 3 && bounded.through == 7 && bounded.sort == 1 && bounded.limit == 20);
        let saturated = feedback_list_query("tenant", "agt-one", u64::MAX, u64::MAX, 0);
        assert(saturated.after == i64::MAX && saturated.through == i64::MAX && saturated.limit == 0);
        let actual = feedback_list_query(owner, agent, after, through, limit);
        assert(actual.owner@ == owner@ && actual.agent@ == agent@);
        assert(actual.sort == 1 && actual.limit as int == limit as int);
    }

    fn list_sequence(owner: &str, agent: &str, schema: i64, row: &StoredFeedbackSubject) {
        let zero = StoredFeedbackSubject { key: "key", owner: "tenant", agent: "agt-one", sequence: 0, schema: 1 };
        let refused = feedback_list_sequence("tenant", "agt-one", 1, &zero);
        assert(refused.is_none()); // checks feedback_list_sequence_rule with message_feedback_client::list_sequence in message_feedback::feedback_list_requires_positive_sequence_and_matching_scope
        let positive = StoredFeedbackSubject { sequence: 7, ..zero };
        let accepted = feedback_list_sequence("tenant", "agt-one", 1, &positive);
        assert(accepted == Some(7u64));
        let actual = feedback_list_sequence(owner, agent, schema, row);
        if let Some(sequence) = actual {
            assert(0 < sequence && sequence as int == row.sequence as int);
            assert(row.owner@ == owner@ && row.agent@ == agent@ && row.schema == schema);
        }
    }

    fn list_item(expected: &str, stored: &str, vote: Option<u64>) {
        proof! { reveal_strlit("key-a"); reveal_strlit("key-b"); }
        let refused = feedback_list_item("key-a", "key-b", Some(17u64));
        assert(refused.is_none()); // checks feedback_list_item_rule with message_feedback_client::list_item in message_feedback::feedback_list_item_requires_the_reconstructed_key_and_original_vote
        let accepted = feedback_list_item("key-a", "key-a", Some(17u64));
        assert(accepted == Some(17u64));
        let vacant = feedback_list_item::<u64>("key-a", "key-a", None);
        assert(vacant.is_none());
        let actual = feedback_list_item(expected, stored, vote);
        assert(expected@ == stored@ ==> actual == vote);
        assert(expected@ != stored@ ==> actual.is_none());
    }

    fn vote_attempt(current: Option<StoredVote>, requested: Option<StoredVote>) {
        let replay = feedback_vote_attempt(Some(StoredVote::Down), Some(StoredVote::Down));
        assert(replay == FeedbackVoteAttempt::Unchanged); // checks feedback_vote_attempt_rule with message_feedback_client::vote_attempt in message_feedback::unchanged_votes_skip_writer_admission
        let changed = feedback_vote_attempt(Some(StoredVote::Down), Some(StoredVote::Up));
        assert(changed == FeedbackVoteAttempt::ObserveAdmission);
        let actual = feedback_vote_attempt(current, requested);
        assert((actual == FeedbackVoteAttempt::Unchanged) == (current == requested));
    }

    fn vote_replacement(requested: Option<StoredVote>, allowed: bool, expanded: Option<bool>) {
        let clear = feedback_vote_replacement(None, false, Some(false));
        assert(!clear); // checks feedback_vote_replacement_rule with message_feedback_client::vote_replacement in message_feedback::closed_admission_only_allows_nonempty_legacy_votes
        let legacy = feedback_vote_replacement(Some(StoredVote::Down), false, Some(false));
        assert(legacy);
        let retained = feedback_vote_replacement(Some(StoredVote::Up), false, Some(true));
        assert(!retained);
        let permitted_clear = feedback_vote_replacement(None, true, Some(true));
        assert(permitted_clear);
        let actual = feedback_vote_replacement(requested, allowed, expanded);
        assert(allowed ==> actual);
        assert(!allowed && actual ==> requested.is_some() && expanded != Some(true));
    }

    fn vote_retry(completed: u8) {
        let exhausted = feedback_vote_retry(32);
        assert(exhausted.is_none()); // checks feedback_vote_retry_rule with message_feedback_client::vote_retry in message_feedback::contention_stops_after_the_thirty_second_attempt
        let last = feedback_vote_retry(31);
        assert(last == Some(32u8));
        let first = feedback_vote_retry(0);
        assert(first == Some(1u8));
        let actual = feedback_vote_retry(completed);
        if let Some(next) = actual {
            assert(completed < 32 && next as int == completed as int + 1);
        }
    }

    fn reason_attempt(stored: u64, proposed: u64) {
        let replay = feedback_reason_attempt(7, 7);
        assert(replay == FeedbackReasonAttempt::Replay);
        let fresh = feedback_reason_attempt(7, 8);
        assert(fresh == FeedbackReasonAttempt::Changed); // checks feedback_reason_attempt_rule with message_feedback_client::reason_attempt in message_feedback::reason_replay_requires_the_accepted_version
        let actual = feedback_reason_attempt(stored, proposed);
        assert((actual == FeedbackReasonAttempt::Replay) == (stored == proposed));
    }

    fn reason_admission(allows: bool) {
        let denied = feedback_reason_admission(false);
        assert(denied == FeedbackReasonAdmission::Forbidden); // checks feedback_reason_admission_rule with message_feedback_client::reason_admission in message_feedback::new_reason_publication_requires_writer_admission
        let permitted = feedback_reason_admission(true);
        assert(permitted == FeedbackReasonAdmission::Write);
        let actual = feedback_reason_admission(allows);
        assert((actual == FeedbackReasonAdmission::Write) == allows);
    }

    fn reason_write(applied: bool) {
        let lost = feedback_reason_write(false);
        assert(lost == FeedbackReasonWrite::ReadStored); // checks feedback_reason_write_rule with message_feedback_client::reason_write in message_feedback::lost_reason_replacement_requires_one_readback
        let won = feedback_reason_write(true);
        assert(won == FeedbackReasonWrite::ReturnProposed);
        let actual = feedback_reason_write(applied);
        assert((actual == FeedbackReasonWrite::ReturnProposed) == applied);
    }

    fn reason_readback(stored: u64, proposed: u64) {
        let fresh = feedback_reason_readback(7, 8);
        assert(fresh == FeedbackReasonReadback::Conflict); // checks feedback_reason_readback_rule with message_feedback_client::reason_readback in message_feedback::lost_reason_replacement_only_accepts_the_durable_replay
        let replay = feedback_reason_readback(8, 8);
        assert(replay == FeedbackReasonReadback::ReturnStored);
        let actual = feedback_reason_readback(stored, proposed);
        assert((actual == FeedbackReasonReadback::ReturnStored) == (stored == proposed));
        assert((actual == FeedbackReasonReadback::Conflict) == (stored != proposed));
    }

    fn detail_fields() {
        let fields = feedback_detail_fields();
        assert(fields@[4]@ == "last_request"@); // checks feedback_detail_fields_rule with message_feedback_client::detail_fields in message_feedback::detail_fields_keep_the_existing_storage_order
        assert(fields@.len() == 5);
        assert(fields@[0]@ == "version"@ && fields@[1]@ == "reasons"@);
        assert(fields@[2]@ == "comment"@ && fields@[3]@ == "updated_at"@);
    }

    fn detail_presence(present: [bool; 5]) {
        let last_only = feedback_detail_presence([false, false, false, false, true]);
        assert(last_only); // checks feedback_detail_presence_rule with message_feedback_client::detail_presence in message_feedback::any_single_detail_field_indicates_expanded_storage
        let legacy = feedback_detail_presence([false, false, false, false, false]);
        assert(!legacy);
        let actual = feedback_detail_presence(present);
        assert(actual <==> present@[0] || present@[1] || present@[2] || present@[3] || present@[4]);
    }

    fn legacy_encoding(expanded: bool) {
        let retained = feedback_legacy_encoding(true);
        assert(retained.is_none()); // checks feedback_legacy_encoding_rule with message_feedback_client::legacy_encoding in message_feedback::only_legacy_encoding_removes_the_five_detail_fields
        let legacy = feedback_legacy_encoding(false);
        assert(legacy.is_some() && legacy.unwrap()@[0]@ == "version"@ && legacy.unwrap()@[4]@ == "last_request"@);
        let actual = feedback_legacy_encoding(expanded);
        assert(expanded == actual.is_none());
    }

    fn check_identity_parts(owner: &u64, agent: &u64, sequence: u64) {
        let exact = feedback_identity_parts(&7u64, &8u64, 9);
        assert(exact.2 == 9); // checks feedback_identity_parts_rule with message_feedback_client::check_identity_parts in message_feedback::feedback_identity_preserves_owner_agent_and_sequence
        assert(*exact.0 == 7 && *exact.1 == 8);
        let parts = feedback_identity_parts(owner, agent, sequence);
        assert(*parts.0 == *owner && *parts.1 == *agent && parts.2 == sequence);
    }

    fn check_stored_vote() {
        let up = stored_vote(true);
        let down = stored_vote(false);
        assert(up is Up && down is Down); // checks stored_vote_rule with message_feedback_client::check_stored_vote in message_feedback::each_domain_vote_keeps_its_direction
    }
}
