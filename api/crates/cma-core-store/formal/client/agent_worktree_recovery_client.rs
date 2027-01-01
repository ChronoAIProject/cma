use cma_core_store::agent_worktree_recovery::rules::*;
use cma_core_store::compared::rules::Compared;
use cma_core_store::workspaces::rules::StoredCell;
use vstd::prelude::*;

verus! {
    fn same(left: &u8, right: &u8) -> (same: bool)
        ensures same == (*left == *right),
    {
        *left == *right
    }

    pub fn a_stranger_finds_no_agent(subject: &str, other: &str)
        requires other@ != subject@,
    {
        let own = RecoveryCaller { controls_any: false, uses_own: true, subject, owner: subject };
        let owner = recovery_is_visible(own);
        let strange = recovery_is_visible(RecoveryCaller { owner: other, ..own });
        let barred = recovery_is_visible(RecoveryCaller { uses_own: false, ..own });
        let administrator = recovery_is_visible(RecoveryCaller { controls_any: true, uses_own: false, subject, owner: other });
        assert(owner && !strange && !barred && administrator); // checks recovery_caller_rule as worktree-recovery-caller with agent_worktree_recovery_client::a_stranger_finds_no_agent in agent_worktree_recovery::only_the_owner_or_an_administrator_finds_the_agent
    }

    pub fn a_count_never_wraps(live: u64)
        requires live > 255,
    {
        let few = counted_agents(3);
        let most = counted_agents(255);
        let many = counted_agents(live);
        assert(few == 3 && most == 255 && many == 255); // checks recovery_count_rule as worktree-recovery-count with agent_worktree_recovery_client::a_count_never_wraps in agent_worktree_recovery::a_full_workspace_and_a_replay_change_nothing
    }

    pub fn a_taken_key_is_a_conflict() {
        let refused = attempt_end(AttemptFailure::Refused);
        let aborted = attempt_end(AttemptFailure::Driver { transient: true, duplicate: true });
        let taken = attempt_end(AttemptFailure::Driver { transient: false, duplicate: true });
        let broken = attempt_end(AttemptFailure::Driver { transient: false, duplicate: false });
        assert(refused is Refusal && aborted is Again && taken is Conflict && broken is Unavailable); // checks recovery_attempt_rule as worktree-recovery-attempt with agent_worktree_recovery_client::a_taken_key_is_a_conflict in agent_worktree_recovery::an_uncertain_recovery_is_never_allocated_again
    }

    pub fn an_uncertain_commit_is_searched(written: u64, at: u64) {
        let empty = uncertain_commit(None::<u64>, Some(at));
        let untimed = uncertain_commit(Some(written), None::<u64>);
        let proof = uncertain_commit(Some(written), Some(at));
        assert(empty is Report && untimed is Untimed && proof == (UncertainCommit::Prove { written, at })); // checks recovery_uncertain_rule as worktree-recovery-uncertain with agent_worktree_recovery_client::an_uncertain_commit_is_searched in agent_worktree_recovery::an_uncertain_recovery_is_never_allocated_again
    }

    pub fn each_term_has_its_own_path(field: &'static str) {
        let id = lock_path(LockTerm::Id);
        let version = lock_path(LockTerm::Version);
        let revision = lock_path(LockTerm::Revision);
        let absent = lock_path(LockTerm::Absent(field));
        let child = lock_path(LockTerm::ChildAgent);
        let number = lock_path(LockTerm::NextNumber);
        let column = lock_path(LockTerm::LastSequence);
        let recorded = lock_path(LockTerm::RecordedSequence);
        assert(id@ == "_id"@ && version@ == "document_schema_version"@ && revision@ == "revision"@ && absent@ == field@ && child@ == "record.agent_id"@ && number@ == "next_worktree_number"@ && column@ == "last_seq"@ && recorded@ == "record.conversation.last_seq"@); // checks recovery_path_rule as worktree-recovery-path with agent_worktree_recovery_client::each_term_has_its_own_path in agent_worktree_recovery::each_row_is_selected_as_it_was_read
    }

    /// The row that was read. It also has a field that no term forbids, so not every list of terms selects it.
    pub open spec fn exact(read: spec_fn(LockTerm) -> int, kept: Seq<char>) -> StoredRow {
        StoredRow { cell: |term: LockTerm| StoredCell::One(read(term)), fields: Set::empty().insert(kept) }
    }

    /// The same row with another value in one field.
    pub open spec fn changed(read: spec_fn(LockTerm) -> int, kept: Seq<char>, field: LockTerm, other: int) -> StoredRow {
        StoredRow {
            cell: |term: LockTerm| if term == field { StoredCell::One(other) } else { StoredCell::One(read(term)) },
            ..exact(read, kept)
        }
    }

    /// The same row with one more field.
    pub open spec fn marked(read: spec_fn(LockTerm) -> int, kept: Seq<char>, field: Seq<char>) -> StoredRow {
        StoredRow { fields: Set::empty().insert(kept).insert(field), ..exact(read, kept) }
    }

    pub fn a_cleaned_parent_is_not_fenced(read: Ghost<spec_fn(LockTerm) -> int>, other: Ghost<int>, kept: &str)
        requires kept@ != "channel_reuse_cleanup_execution"@, kept@ != "owned_workspace_cleanup_admission_v1"@,
            other@ != read@(LockTerm::Id), other@ != read@(LockTerm::Version), other@ != read@(LockTerm::Revision),
    {
        let terms = parent_lock_terms();
        assert(five_selected(terms, exact(read@, kept@), read@) && !five_selected(terms, changed(read@, kept@, LockTerm::Id, other@), read@) && !five_selected(terms, changed(read@, kept@, LockTerm::Version, other@), read@) && !five_selected(terms, changed(read@, kept@, LockTerm::Revision, other@), read@) && !five_selected(terms, marked(read@, kept@, "channel_reuse_cleanup_execution"@), read@) && !five_selected(terms, marked(read@, kept@, "owned_workspace_cleanup_admission_v1"@), read@)); // checks worktree_recovery_parent_rule as worktree-recovery-parent with agent_worktree_recovery_client::a_cleaned_parent_is_not_fenced in agent_worktree_recovery::each_row_is_selected_as_it_was_read
    }

    pub fn the_worktree_of_another_agent_stays(read: Ghost<spec_fn(LockTerm) -> int>, other: Ghost<int>, kept: &str)
        requires kept@ != "channel_reuse_cleanup_execution"@,
            other@ != read@(LockTerm::ChildAgent), other@ != read@(LockTerm::Revision),
    {
        let terms = worktree_lock_terms();
        assert(five_selected(terms, exact(read@, kept@), read@) && !five_selected(terms, changed(read@, kept@, LockTerm::ChildAgent, other@), read@) && !five_selected(terms, changed(read@, kept@, LockTerm::Revision, other@), read@) && !five_selected(terms, marked(read@, kept@, "channel_reuse_cleanup_execution"@), read@)); // checks recovery_worktree_rule as worktree-recovery-worktree with agent_worktree_recovery_client::the_worktree_of_another_agent_stays in agent_worktree_recovery::each_row_is_selected_as_it_was_read
    }

    pub fn a_number_is_given_once(read: Ghost<spec_fn(LockTerm) -> int>, other: Ghost<int>, kept: &str)
        requires kept@ != "channel_reuse_cleanup_execution"@, kept@ != "owned_workspace_cleanup_admission_v1"@,
            other@ != read@(LockTerm::NextNumber), other@ != read@(LockTerm::Revision),
    {
        let terms = workspace_lock_terms();
        assert(six_selected(terms, exact(read@, kept@), read@) && !six_selected(terms, changed(read@, kept@, LockTerm::NextNumber, other@), read@) && !six_selected(terms, changed(read@, kept@, LockTerm::Revision, other@), read@) && !six_selected(terms, marked(read@, kept@, "channel_reuse_cleanup_execution"@), read@) && !six_selected(terms, marked(read@, kept@, "owned_workspace_cleanup_admission_v1"@), read@)); // checks recovery_workspace_rule as worktree-recovery-workspace with agent_worktree_recovery_client::a_number_is_given_once in agent_worktree_recovery::each_row_is_selected_as_it_was_read
    }

    pub fn a_written_log_keeps_its_agent(read: Ghost<spec_fn(LockTerm) -> int>, other: Ghost<int>, kept: &str)
        requires kept@ != "channel_reuse_cleanup_execution"@, kept@ != "channel_history_seal"@,
            other@ != read@(LockTerm::Revision), other@ != read@(LockTerm::LastSequence), other@ != read@(LockTerm::RecordedSequence),
    {
        let terms = agent_lock_terms();
        assert(six_selected(terms, exact(read@, kept@), read@) && !six_selected(terms, changed(read@, kept@, LockTerm::Revision, other@), read@) && !six_selected(terms, changed(read@, kept@, LockTerm::LastSequence, other@), read@) && !six_selected(terms, changed(read@, kept@, LockTerm::RecordedSequence, other@), read@) && !six_selected(terms, marked(read@, kept@, "channel_reuse_cleanup_execution"@), read@) && !six_selected(terms, marked(read@, kept@, "channel_history_seal"@), read@)); // checks recovery_agent_rule as worktree-recovery-agent with agent_worktree_recovery_client::a_written_log_keeps_its_agent in agent_worktree_recovery::each_row_is_selected_as_it_was_read
    }

    pub fn only_a_used_fence_is_compared(fence: u64)
        requires fence > 0,
    {
        let unused = predecessor_fence(0);
        let used = predecessor_fence(fence);
        assert(unused is None && used == Some(fence)); // checks recovery_fence_rule as worktree-recovery-fence with agent_worktree_recovery_client::only_a_used_fence_is_compared in agent_worktree_recovery::each_row_is_selected_as_it_was_read
    }

    pub fn a_segmented_log_has_its_own_writer(version: i64) {
        let segmented = agent_write(Some(version));
        let old = agent_write(None::<i64>);
        assert(segmented is Publication && old is Replacement); // checks recovery_write_rule as worktree-recovery-write with agent_worktree_recovery_client::a_segmented_log_has_its_own_writer in agent_worktree_recovery::a_recovery_writes_one_plan_under_its_locks
    }

    pub fn a_workspace_that_went_back_proves_nothing(written: RecoveryParents<'_>, other: &str)
        requires
            written.workspace_revision > 0, written.next_number > 0, written.workspace_revision < u64::MAX,
            other@ != written.workspace_owner@, other@ != written.sandbox_owner@, other@ != written.workspace@,
    {
        let exact = parents_prove_recovery(written, written);
        let later = parents_prove_recovery(RecoveryParents { workspace_revision: written.workspace_revision + 1, ..written }, written);
        let earlier = parents_prove_recovery(RecoveryParents { workspace_revision: written.workspace_revision - 1, ..written }, written);
        let reused = parents_prove_recovery(RecoveryParents { next_number: written.next_number - 1, ..written }, written);
        let moved = parents_prove_recovery(RecoveryParents { workspace: other, ..written }, written);
        let foreign = parents_prove_recovery(RecoveryParents { workspace_owner: other, ..written }, written);
        let taken = parents_prove_recovery(RecoveryParents { sandbox_owner: other, ..written }, written);
        assert(exact && later && !earlier && !reused && !moved && !foreign && !taken); // checks recovery_parents_rule as worktree-recovery-parents with agent_worktree_recovery_client::a_workspace_that_went_back_proves_nothing in agent_worktree_recovery::a_commit_stays_unknown_without_its_exact_evidence
    }

    /// The written Agent has the values 1, 2 and 3.
    fn found<'a, E: Fn(&'a u8, &'a u8) -> bool + Copy>(agent: &'a u8, revision: u64, lease: &'a u8, recoveries: &'a u8, written: u64, equal: E) -> (found: RecoveredAgent<'a, u8, E, u8, E, u8, E>)
        ensures
            found.agent == (Compared { actual: agent, expected: &1u8, equal }),
            found.lease == (Compared { actual: lease, expected: &2u8, equal }),
            found.recoveries == (Compared { actual: recoveries, expected: &3u8, equal }),
            found.revision == revision, found.written_revision == written,
    {
        RecoveredAgent {
            agent: Compared { actual: agent, expected: &1u8, equal },
            revision,
            written_revision: written,
            lease: Compared { actual: lease, expected: &2u8, equal },
            recoveries: Compared { actual: recoveries, expected: &3u8, equal },
        }
    }

    pub fn a_later_agent_still_proves_its_recovery(revision: u64)
        requires 0 < revision < u64::MAX,
    {
        let exact = agent_proves_recovery(found(&1, revision, &2, &3, revision, same));
        let later = agent_proves_recovery(found(&1, revision + 1, &9, &3, revision, same));
        let released = agent_proves_recovery(found(&1, revision, &9, &3, revision, same));
        let earlier = agent_proves_recovery(found(&1, revision - 1, &2, &3, revision, same));
        let other = agent_proves_recovery(found(&9, revision, &2, &3, revision, same));
        let forgotten = agent_proves_recovery(found(&1, revision + 1, &2, &9, revision, same));
        assert(exact && later && !released && !earlier && !other && !forgotten); // checks recovery_agent_evidence_rule as worktree-recovery-evidence with agent_worktree_recovery_client::a_later_agent_still_proves_its_recovery in agent_worktree_recovery::a_commit_stays_unknown_without_its_exact_evidence
    }

    pub fn each_worktree_must_prove_the_recovery() {
        let proved = recovery_is_proved(true, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(true) { Ok(true) }, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(true) { Ok(true) });
        let agent = recovery_is_proved(false, || -> (r: Result<bool, u8>) requires false { Ok(true) }, || -> (r: Result<bool, u8>) requires false { Ok(true) });
        let retained = recovery_is_proved(true, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(false) { Ok(false) }, || -> (r: Result<bool, u8>) requires false { Ok(true) });
        let successor = recovery_is_proved(true, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(true) { Ok(true) }, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(false) { Ok(false) });
        let unread = recovery_is_proved(true, || -> (r: Result<bool, u8>) ensures r == Err::<bool, u8>(7) { Err(7) }, || -> (r: Result<bool, u8>) requires false { Ok(true) });
        let later = recovery_is_proved(true, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(true) { Ok(true) }, || -> (r: Result<bool, u8>) ensures r == Err::<bool, u8>(8) { Err(8) });
        assert(proved == Ok::<bool, u8>(true) && agent == Ok::<bool, u8>(false) && retained == Ok::<bool, u8>(false) && successor == Ok::<bool, u8>(false) && unread == Err::<bool, u8>(7) && later == Err::<bool, u8>(8)); // checks recovery_proof_rule as worktree-recovery-proof with agent_worktree_recovery_client::each_worktree_must_prove_the_recovery in joined_evidence::a_recovery_needs_its_agent_and_both_worktrees
    }

    /// The same evidence has one answer, an error included.
    proof fn a_recovery_has_one_answer<E, F: FnOnce() -> Result<bool, E>, G: FnOnce() -> Result<bool, E>>(
        agent: bool, retained: F, successor: G, one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            recovery_reads_answer(agent, retained, successor),
            recovery_proof_rule(agent, retained, successor, one),
            recovery_proof_rule(agent, retained, successor, other),
        ensures
            one == other,
    {
    }
}
