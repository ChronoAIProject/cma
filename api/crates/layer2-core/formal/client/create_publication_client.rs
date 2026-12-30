mod create_publication_cases {
    use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;
    use cma_operation_runner::fenced_timeout::RollbackCause;
    use cma_sandbox_domain::{lease::OpExecPhase, status::SandboxStatus};
    use layer2_core::sandbox::store::create_publication_rules::{
        create_failure_description, create_success_revision, prepared_child_fence,
        prepared_create_custody, prepared_claim_epoch, prepared_rollback_marker, prepared_terminal_live, PreparedMarker,
        prepared_admission_lineage, prepared_stage_inputs, prepared_command_revision, PreparedChildIdentity, PreparedCommandWork,
        cleanup_member_at, prepared_cleanup_member, PreparedCleanupMember,
        prepared_forward_readback, prepared_rollback_readback, PreparedTerminal,
    };
    use vstd::prelude::*;

    verus! {

    pub fn check_create_success_revision(
        sandbox: &str, target: &str, status: SandboxStatus, phase: OpExecPhase,
        generation: u64, revision: u64,
    ) {
        let found = create_success_revision(sandbox, target, status, phase, generation, revision);
        assert((found is Some) <==> sandbox@ == target@ && status is Provisioning && phase is Executing && generation == 1 && revision < u64::MAX); // checks create_success_revision_result with create_publication_cases::check_create_success_revision in only_the_exact_executing_create_advances_the_parent
        if let Some(next) = found {
            assert(next as int == revision as int + 1);
        }
        let last = create_success_revision("s", "s", SandboxStatus::Provisioning, OpExecPhase::Executing, 1, u64::MAX - 1);
        assert(last == Some(u64::MAX));
        let overflow = create_success_revision("s", "s", SandboxStatus::Provisioning, OpExecPhase::Executing, 1, u64::MAX);
        assert(overflow is None);
        let rollback = create_success_revision("s", "s", SandboxStatus::Provisioning, OpExecPhase::FencingRollback, 1, 7);
        assert(rollback is None);
    }

    pub fn check_create_failure_description(cause: RollbackCause) {
        let (class, detail) = create_failure_description(cause);
        assert(cause is Deadline ==> class@ == "sandbox_create_timeout"@); // checks create_failure_description_result with create_publication_cases::check_create_failure_description in rollback_keeps_each_exact_create_diagnostic
        assert(cause is EffectRefused ==> class@ == "sandbox_create_refused"@);
        assert(cause is CreateCredentialExpiry ==> class@ == "terminal_security"@);
        assert(cause is CreateCredentialExpiry ==> detail@ == "The managed Sandbox credential expires within the safety margin"@);
        assert(!(cause is CreateCredentialExpiry) ==> detail@ == "Sandbox creation did not complete"@);
    }

    pub fn check_prepared_create_custody(runtime: Option<u64>, claim: u64, previous: u64) {
        let custody = prepared_create_custody(runtime, claim, Some(previous));
        assert((custody is Some) <==> runtime == Some(claim) && claim > 0 && previous > 0 && previous < i64::MAX as u64 - 1); // checks prepared_create_custody_result with create_publication_cases::check_prepared_create_custody in prepared_custody_keeps_the_original_generation_and_advances_the_warm_fence
        if let Some((generation, fence)) = custody {
            assert(generation == claim && fence as int == previous as int + 1);
        }
        let legacy = prepared_create_custody(Some(1), 1, None);
        assert(legacy == Some((1u64, 1u64)));
        let last = prepared_create_custody(Some(2), 2, Some(i64::MAX as u64 - 2));
        assert(last == Some((2u64, (i64::MAX as u64 - 1) as u64)));
        let overflow = prepared_create_custody(Some(2), 2, Some(i64::MAX as u64 - 1));
        assert(overflow is None);
        let foreign = prepared_create_custody(Some(2), 3, Some(7));
        assert(foreign is None);
    }

    pub fn check_prepared_child_fence(origin: u64) {
        let fence = prepared_child_fence(origin);
        assert(origin == 1 ==> fence == 1); // checks prepared_child_fence_result with create_publication_cases::check_prepared_child_fence in prepared_child_fence_keeps_historical_admission_and_the_current_floor
        assert(origin == 0 || origin == 2 || origin == 3 ==> fence == 2);
        assert(origin >= 4 ==> fence as int + 1 == origin as int);
        let successor = prepared_child_fence(9);
        assert(successor == 8);
    }

    pub fn check_prepared_claim_epoch(old: &str, new: &str, epoch: u64) {
        let successor = prepared_claim_epoch(old, new, epoch);
        assert((successor is Some) <==> new@.len() > 0 && epoch > 0 && (epoch < i64::MAX as u64 || (epoch == i64::MAX as u64 && old@ == new@))); // checks prepared_claim_epoch_result with create_publication_cases::check_prepared_claim_epoch in numbered_prepared_takeover_advances_only_replacement_epoch
        if let Some(next) = successor {
            assert(old@ == new@ ==> next == epoch);
            assert(old@ != new@ ==> next as int == epoch as int + 1);
        }
        let replaced = prepared_claim_epoch("old", "new", 3);
        proof { reveal_strlit("old"); reveal_strlit("new"); }
        assert(replaced == Some(4));
    }

    pub fn check_prepared_rollback_marker(now: i64, deadline: i64, until: i64) {
        let requested = Some(RollbackCause::Deadline);
        let marker = prepared_rollback_marker(OpExecPhase::Executing, until, deadline, now, None, requested);
        assert((marker is Install) <==> now < until && now >= deadline); // checks prepared_rollback_marker_result with create_publication_cases::check_prepared_rollback_marker in prepared_marker_keeps_the_first_cause_and_the_exact_deadline
        assert(now >= until ==> marker is Superseded);
        let first = Some(RollbackCause::CreateCredentialExpiry);
        let replay = prepared_rollback_marker(OpExecPhase::FencingRollback, 20, 15, 10, first, requested);
        assert(replay == PreparedMarker::Replay(RollbackCause::CreateCredentialExpiry));
        let missing = prepared_rollback_marker(OpExecPhase::FencingRollback, 20, 15, 10, None, requested);
        assert(missing is Corrupt);
    }

    pub fn check_prepared_terminal_live(phase: OpExecPhase, until: i64, deadline: i64, now: i64) {
        let write = prepared_terminal_live(phase, OpExecPhase::Executing, until, deadline, now);
        assert(write <==> phase is Executing && now < until && now < deadline); // checks prepared_terminal_live_result with create_publication_cases::check_prepared_terminal_live in prepared_terminal_uses_the_current_phase_and_exclusive_expiry
        let rollback = prepared_terminal_live(phase, OpExecPhase::FencingRollback, until, deadline, now);
        assert(rollback <==> phase is FencingRollback && now < until);
        let late = prepared_terminal_live(OpExecPhase::FencingRollback, OpExecPhase::FencingRollback, 20, 10, 12);
        assert(late);
        let expired = prepared_terminal_live(OpExecPhase::FencingRollback, OpExecPhase::FencingRollback, 20, 10, 20);
        assert(!expired);
    }


    pub fn check_prepared_admission_lineage(a: PreparedChildIdentity<'_>, b: PreparedChildIdentity<'_>) {
        let lifecycle = match (a.lifecycle, b.lifecycle) {
            (Some(parent), Some(agent)) => parent == agent,
            _ => false,
        };
        let same = lifecycle && a.owner == b.owner && a.workspace == b.workspace
            && a.worktree == b.worktree && a.agent == b.agent;
        let accepted = prepared_admission_lineage(a, b);
        assert(accepted == same); // checks prepared_admission_lineage_result with create_publication_cases::check_prepared_admission_lineage in prepared_child_requires_every_reserved_identity
        let reserved = PreparedChildIdentity { lifecycle: Some("op"), owner: "owner", workspace: "w", worktree: "t", agent: "a" };
        let matching = PreparedChildIdentity { lifecycle: Some("op"), owner: "owner", workspace: "w", worktree: "t", agent: "a" };
        let accepted = prepared_admission_lineage(reserved, matching);
        assert(accepted);
        let reserved = PreparedChildIdentity { lifecycle: Some("op"), owner: "owner", workspace: "w", worktree: "t", agent: "a" };
        let trigger = PreparedChildIdentity { lifecycle: None, owner: "owner", workspace: "w", worktree: "t", agent: "a" };
        let accepted = prepared_admission_lineage(reserved, trigger);
        assert(!accepted);
    }

    pub fn check_prepared_stage_inputs(directory: Option<&str>, ready: bool, at: &str, event: &str, saved: &str, digest: &str) {
        let accepted = prepared_stage_inputs(directory, ready, at, event, saved, digest);
        assert(accepted <==> directory is Some && ready && at@ == event@ && saved@ == digest@); // checks prepared_stage_inputs_result with create_publication_cases::check_prepared_stage_inputs in prepared_stage_requires_ready_directory_exact_event_and_digest
        let accepted = prepared_stage_inputs(Some("project"), true, "time", "time", "a", "a");
        assert(accepted);
        let accepted = prepared_stage_inputs(None, true, "time", "time", "a", "a");
        assert(!accepted);
    }

    pub fn check_prepared_command_revision(
        id: &str, slot: Option<&str>, status: AgentResponseStatus, revision: u64,
        released: Option<u64>, interrupted: bool, work: PreparedCommandWork,
    ) {
        let untouched = work.deferred_attempts == 0 && !work.leased && !work.dispatched
            && !work.failed && !work.observed;
        let same_slot = match slot { Some(stored) => stored == id, None => false };
        let next = prepared_command_revision(id, slot, status, revision, released, interrupted, work);
        assert((next is Some) <==> same_slot && status is Queued && released is None && !interrupted && untouched && revision < u64::MAX); // checks prepared_command_revision_result with create_publication_cases::check_prepared_command_revision in prepared_command_advances_only_its_untouched_queued_slot
        if let Some(value) = next {
            assert(value as int == revision as int + 1);
        }
        let untouched = PreparedCommandWork { deferred_attempts: 0, leased: false, dispatched: false, failed: false, observed: false };
        let advanced = prepared_command_revision("id", Some("id"), AgentResponseStatus::Queued, 1, None, false, untouched);
        assert(advanced == Some(2));
        let untouched = PreparedCommandWork { deferred_attempts: 0, leased: false, dispatched: false, failed: false, observed: false };
        let absent = prepared_command_revision("id", None, AgentResponseStatus::Queued, 1, None, false, untouched);
        assert(absent is None);
    }


    pub fn check_prepared_cleanup_member(name: &str, uid: &str, pvc: &str, foreign_pvc: &str, rows: &[PreparedCleanupMember<'_>])
        requires pvc@ != foreign_pvc@,
    {
        let target = (name, uid, pvc);
        let found = prepared_cleanup_member(target, rows);
        let ghost limit = match found { Some(index) => index as int, None => rows@.len() as int };
        assert forall|i: int| 0 <= i < limit implies
            (#[trigger] rows@[i]).name@ != name@ || rows@[i].sandbox_uid@ != uid@
            || !(rows@[i].pvc_uid matches Some(saved) && saved@ == pvc@) by {
            assert(!cleanup_member_at(target, rows@, i));
        }
        let ghost exact_match = match found {
            Some(index) => index < rows@.len() && rows@[index as int].name@ == name@
                && rows@[index as int].sandbox_uid@ == uid@
                && (rows@[index as int].pvc_uid matches Some(saved) && saved@ == pvc@),
            None => true,
        };
        let exact = PreparedCleanupMember { name, sandbox_uid: uid, pvc_uid: Some(pvc) };
        let wrong = PreparedCleanupMember { name, sandbox_uid: uid, pvc_uid: Some(foreign_pvc) };
        let mixed = [wrong, exact];
        let foreign = [wrong];
        let candidates = mixed.as_slice();
        let wrong_only = foreign.as_slice();
        let selected = prepared_cleanup_member(target, candidates);
        let refused = prepared_cleanup_member(target, wrong_only);
        assert(candidates@ =~= seq![wrong, exact]);
        assert(wrong_only@ =~= seq![wrong]);
        assert(cleanup_member_at(target, candidates@, 1));
        assert(exact_match && selected == Some(1usize) && refused is None); // checks prepared_cleanup_member_result with create_publication_cases::check_prepared_cleanup_member in prepared_cleanup_requires_one_exact_native_member
    }

    pub fn check_prepared_forward_readback<C, R, H>(status: SandboxStatus, terminal: &PreparedTerminal<C, R, H>) {
        let found = prepared_forward_readback(status, terminal);
        let ghost expected = match terminal {
            PreparedTerminal::Succeeded { credential, resources } => {
                status is Active && found == Some((credential, resources)) || !(status is Active) && found is None
            }
            PreparedTerminal::RolledBack { .. } => found is None,
        };
        assert(expected); // checks prepared_forward_readback_result with create_publication_cases::check_prepared_forward_readback in prepared_forward_replay_reads_only_its_active_record
        let saved: PreparedTerminal<u8, u8, u8> = PreparedTerminal::Succeeded { credential: 3, resources: 5 };
        let active = prepared_forward_readback(SandboxStatus::Active, &saved);
        let stale = prepared_forward_readback(SandboxStatus::Paused, &saved);
        assert(active matches Some((credential, reply)) && *credential == 3 && *reply == 5);
        assert(stale is None);
    }

    pub fn check_prepared_rollback_readback<C, R, H>(status: SandboxStatus, terminal: &PreparedTerminal<C, R, H>, cause: RollbackCause) {
        let found = prepared_rollback_readback(status, terminal, cause);
        let ghost eligible = status is Failed && (terminal matches PreparedTerminal::RolledBack { cause: saved, .. }
            && *saved == cause);
        assert(found == eligible); // checks prepared_rollback_readback_result with create_publication_cases::check_prepared_rollback_readback in prepared_rollback_replay_reads_only_its_failed_cause
        let saved: PreparedTerminal<u8, u8, u8> = PreparedTerminal::RolledBack { cause: RollbackCause::Deadline, release: 7 };
        let exact = prepared_rollback_readback(SandboxStatus::Failed, &saved, RollbackCause::Deadline);
        let changed = prepared_rollback_readback(SandboxStatus::Failed, &saved, RollbackCause::EffectRefused);
        let stale = prepared_rollback_readback(SandboxStatus::Provisioning, &saved, RollbackCause::Deadline);
        assert(exact && !changed && !stale);
    }

    }
}
