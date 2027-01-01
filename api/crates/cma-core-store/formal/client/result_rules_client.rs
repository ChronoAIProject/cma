use vstd::string::StringSliceAdditionalSpecFns;
use cma_core_store::agent_capacity_recovery::result_rules::*;
use vstd::prelude::*;

verus! {
    fn identity(agent: RecoveryIdentity, requested: RecoveryIdentity) {
        if recovery_identity_matches(agent, requested) {
            assert(agent.agent@ == requested.agent@);
            assert(agent.key@ == requested.key@);
        }
        let requested = RecoveryIdentity { agent: "agent", key: "original", fingerprint: "a" };
        let same = recovery_identity_matches(requested, requested);
        assert(same);
        proof { reveal_strlit("a"); reveal_strlit("b"); }
        let changed = RecoveryIdentity { fingerprint: "b", ..requested };
        let other = recovery_identity_matches(changed, requested);
        assert(!other); // checks recovery_identity_result with result_rules_client::identity in recovery_result::recovery_result_keeps_the_original_creation_and_bounds
    }

    fn bounds(facts: RecoveryResultFacts, failure_seq: u64, published_at: &str)
        requires published_at.spec_bytes().len() <= 64,
    {
        if recovery_result_bounds_match(facts, failure_seq) {
            assert(facts.revision > 0);
            assert(facts.through >= failure_seq);
        }
        let facts = RecoveryResultFacts { revision: 12, through: 40, published_at };
        let valid = recovery_result_bounds_match(facts, 40);
        assert(valid);
        let overflow = RecoveryResultFacts { revision: i64::MAX as u64 + 1, ..facts };
        let beyond_signed_revision = recovery_result_bounds_match(overflow, 40);
        assert(!beyond_signed_revision); // checks recovery_result_bounds_result with result_rules_client::bounds in recovery_result::recovery_result_keeps_the_original_creation_and_bounds
    }

    fn completion() {
        proof { reveal_strlit("published"); reveal_strlit("different"); }
        let exact = recovery_result_completion_matches("published", ResultPhase::Completed, Some("published"));
        let missing = recovery_result_completion_matches("published", ResultPhase::Completed, None);
        let other = recovery_result_completion_matches("published", ResultPhase::Completed, Some("different"));
        let admitted = recovery_result_completion_matches("published", ResultPhase::Admitted, None);
        let attaching = recovery_result_completion_matches("published", ResultPhase::Attaching, None);
        let superseded = recovery_result_completion_matches("published", ResultPhase::Superseded, None);
        assert(exact && !other && admitted && attaching && superseded);
        assert(!missing); // checks recovery_result_completion_time_result with result_rules_client::completion in recovery_result::recovery_result_requires_the_exact_completion_time
    }

    fn publication(facts: RecoveryResultFacts, recorded: RecoveryPublication) {
        if recovery_result_publication_matches(facts, recorded, ResultPhase::Completed) {
            assert(recorded.result_revision as int == facts.revision as int);
            assert(recorded.last_seq as int == facts.through as int);
        }
        let facts = RecoveryResultFacts { revision: 12, through: 40, published_at: "published" };
        let recorded = RecoveryPublication { expected_revision: 11, result_revision: 12,
            expected_seq: 39, last_seq: 40, appended_at: "published" };
        let exact = recovery_result_publication_matches(facts, recorded, ResultPhase::Completed);
        assert(exact);
        let without_append = recovery_result_publication_matches(facts, RecoveryPublication {
            expected_seq: 40, ..recorded
        }, ResultPhase::Completed);
        assert(!without_append); // checks recovery_result_publication_result with result_rules_client::publication in recovery_result::recovery_result_checks_the_exact_immutable_publication
    }

    fn log(facts: RecoveryResultFacts, agent: &str, logs: RecoveryLogBatch) {
        if recovery_result_log_matches(facts, ResultPhase::Completed, agent, Some(3), logs) {
            assert(logs matches RecoveryLogBatch::OneStatus(log) && log.agent@ == agent@);
        }
        let facts = RecoveryResultFacts { revision: 12, through: 40, published_at: "published" };
        let log = RecoveryLog { agent: "agent", sequence: 40, appended_at: "published", from: "failed", to: "ready" };
        let idle = recovery_result_log_matches(facts, ResultPhase::Completed, "agent", None, RecoveryLogBatch::OneStatus(log));
        assert(idle);
        proof { reveal_strlit("ready"); reveal_strlit("working"); reveal_strlit("waiting_approval"); }
        let mismatched_turn = recovery_result_log_matches(facts, ResultPhase::Completed, "agent", Some(3), RecoveryLogBatch::OneStatus(log));
        assert(!mismatched_turn); // checks recovery_result_log_result with result_rules_client::log in recovery_result::recovery_result_checks_the_exact_completion_log
    }

    fn a_result_needs_two_digests_its_bounds_and_its_times(bytes: &[u8], short: &[u8], published_at: &str)
        requires bytes@.len() == 32, short@.len() == 31, published_at.spec_bytes().len() <= 64,
    {
        let whole = RetainedDigest { generic: true, bytes };
        let cut = RetainedDigest { generic: true, bytes: short };
        let other = RetainedDigest { generic: false, bytes };
        let facts = RecoveryResultFacts { revision: 12, through: 40, published_at };
        let all = recovery_result_accepted(whole, whole, facts, 39, || -> (r: Option<u64>) ensures r == Some(1u64) { Some(1) }, ResultPhase::Completed, Some(published_at));
        let agent = recovery_result_accepted(cut, whole, facts, 39, || -> (r: Option<u64>) ensures r == Some(1u64) { Some(1) }, ResultPhase::Completed, Some(published_at));
        let logs = recovery_result_accepted(whole, other, facts, 39, || -> (r: Option<u64>) ensures r == Some(1u64) { Some(1) }, ResultPhase::Completed, Some(published_at));
        let bounds = recovery_result_accepted(whole, whole, facts, 41, || -> (r: Option<u64>) ensures r == Some(1u64) { Some(1) }, ResultPhase::Completed, Some(published_at));
        let time = recovery_result_accepted(whole, whole, facts, 39, || -> (r: Option<u64>) ensures r is None { None }, ResultPhase::Completed, Some(published_at));
        let completion = recovery_result_accepted(whole, whole, facts, 39, || -> (r: Option<u64>) ensures r == Some(1u64) { Some(1) }, ResultPhase::Completed, None);
        assert(all && !agent && !logs && !bounds && !time && !completion); // checks recovery_result_accepted_rule with result_rules_client::a_result_needs_two_digests_its_bounds_and_its_times in recovery_result::a_stored_result_needs_both_digests_its_bounds_and_its_times
    }

    fn same_digest(left: &u8, right: &u8) -> (same: bool)
        ensures same == (*left == *right)
    { *left == *right }

    fn a_publication_needs_its_digest_and_its_coordinates() {
        let facts = RecoveryResultFacts { revision: 12, through: 40, published_at: "at" };
        let publication = RecoveryPublication { expected_revision: 11, result_revision: 12, expected_seq: 39, last_seq: 40, appended_at: "at" };
        let both = recovery_publication_accepted(&4u8, &4u8, same_digest, facts, publication, ResultPhase::Completed);
        let digest = recovery_publication_accepted(&5u8, &4u8, same_digest, facts, publication, ResultPhase::Completed);
        let count = recovery_publication_accepted(&4u8, &4u8, same_digest, facts, publication, ResultPhase::Admitted);
        assert(both && !digest && !count); // checks recovery_publication_accepted_rule with result_rules_client::a_publication_needs_its_digest_and_its_coordinates in recovery_result::a_publication_needs_the_same_digest_and_the_same_coordinates
    }

    fn a_vague_time_or_comparison_is_no_answer() {
        let time = || -> (r: Option<u64>) ensures r is Some || r is None { Some(1) };
        assert(time.ensures((), Some(1u64)) && time.ensures((), None));
        assert(!single_time_answer(time));
        let equal = |left: &u8, right: &u8| -> (r: bool) ensures r || !r { true };
        assert(!single_publication_answer(equal, &4u8, &4u8));
    }

    /// The same stored result has one answer.
    proof fn a_stored_result_has_one_answer<T, P: FnOnce() -> Option<T>>(
        agent: RetainedDigest, logs: RetainedDigest, facts: RecoveryResultFacts, failure_seq: u64, published: P, phase: ResultPhase, completed_at: Option<&str>, one: bool, other: bool,
    )
        requires
            recovery_result_time_asked(agent, logs, facts, failure_seq) ==> single_time_answer(published),
            recovery_result_accepted_rule(agent, logs, facts, failure_seq, published, phase, completed_at, one),
            recovery_result_accepted_rule(agent, logs, facts, failure_seq, published, phase, completed_at, other),
        ensures
            one == other,
    {
    }

    /// The same publication has one answer.
    proof fn a_publication_has_one_answer<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
        stored: &'a T, computed: &'a T, equal: F, facts: RecoveryResultFacts, publication: RecoveryPublication, phase: ResultPhase, one: bool, other: bool,
    )
        requires
            single_publication_answer(equal, stored, computed),
            recovery_publication_accepted_rule(stored, computed, equal, facts, publication, phase, one),
            recovery_publication_accepted_rule(stored, computed, equal, facts, publication, phase, other),
        ensures
            one == other,
    {
    }
}
