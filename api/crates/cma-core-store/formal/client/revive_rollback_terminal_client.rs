use cma_core_store::retained_provider_readback::revive_rollback_terminal::*;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationResource};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

fn reviving_sandbox_must_be_in_the_rollback_phase() {
    let rollback = revive_rollback_start(
        &OperationResource::Sandbox, MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback,
    );
    let executing = revive_rollback_start(
        &OperationResource::Sandbox, MajorOpKind::ReviveSandbox, OpExecPhase::Executing,
    );
    let pause = revive_rollback_start(
        &OperationResource::Sandbox, MajorOpKind::PauseSandbox, OpExecPhase::FencingRollback,
    );
    assert(rollback && !executing && !pause); // checks revive_rollback_start_result as revive_rollback_start_result with revive_rollback_terminal_client::reviving_sandbox_must_be_in_the_rollback_phase in revive_rollback_terminal::rollback_start_and_reads_preserve_the_exact_order
}

fn early_replay_requires_the_cause_and_proof(
    cause: &str, proof: &str, foreign_cause: &str, foreign_proof: &str,
)
    requires cause@ != foreign_cause@, proof@ != foreign_proof@,
{
    let expected = ReviveRollbackEvidence { cause: Some(cause), proof_sha256: Some(proof) };
    let wrong_cause = ReviveRollbackEvidence { cause: Some(foreign_cause), proof_sha256: Some(proof) };
    let wrong_proof = ReviveRollbackEvidence { cause: Some(cause), proof_sha256: Some(foreign_proof) };
    let missing_proof = ReviveRollbackEvidence { cause: Some(cause), proof_sha256: None };
    let missing_cause = ReviveRollbackEvidence { cause: None, proof_sha256: Some(proof) };
    let exact = revive_rollback_replay(expected, Some(expected));
    let cause_mismatch = revive_rollback_replay(expected, Some(wrong_cause));
    let proof_mismatch = revive_rollback_replay(expected, Some(wrong_proof));
    let missing = revive_rollback_replay(expected, None);
    let no_proof = revive_rollback_replay(expected, Some(missing_proof));
    let no_cause = revive_rollback_replay(expected, Some(missing_cause));
    let ghost exact_replay = exact == Confirmed::Replayed(()) && cause_mismatch is Superseded
        && proof_mismatch is Superseded && missing is Superseded
        && no_proof is Superseded && no_cause is Superseded;
    assert(exact_replay); // checks revive_rollback_replay_result as revive_rollback_replay_result with revive_rollback_terminal_client::early_replay_requires_the_cause_and_proof in revive_rollback_terminal::rollback_replay_requires_both_scalar_fields
}

fn rollback_reads_the_current_row_before_trying_early_replay() {
    use ReviveRollbackAction as Action;
    use ReviveRollbackObservation as Seen;

    let current = revive_rollback_action::<u64>(Seen::Fence(ReviveRollbackFence::Current));
    let stale = revive_rollback_action::<u64>(Seen::Fence(ReviveRollbackFence::Stale));
    let superseded = revive_rollback_action::<u64>(Seen::Fence(ReviveRollbackFence::Superseded));
    let present = revive_rollback_action(Seen::Phase(Some(17u64)));
    let missing = revive_rollback_action::<u64>(Seen::Phase(None));
    let pinned = revive_rollback_action::<u64>(Seen::RestorePin(true));
    let prepare = revive_rollback_action::<u64>(Seen::RestorePin(false));
    let admitted = revive_rollback_action::<u64>(Seen::Renewal(Some(29)));
    let no_issuance = revive_rollback_action::<u64>(Seen::Renewal(None));
    let live_agent = revive_rollback_action(Seen::UnpausedAgent(Some(4u64)));
    let paused = revive_rollback_action::<u64>(Seen::UnpausedAgent(None));
    let ghost ordered_reads = current is ReadCurrent && stale == Action::Return(Confirmed::StaleFence)
        && superseded == Action::Return(Confirmed::Superseded)
        && present == Action::Current(17u64) && missing is ReadReplay
        && pinned == Action::Return(Confirmed::Superseded) && prepare is Prepare
        && admitted == Action::ReadIssuance(29) && no_issuance is ReadUnpausedAgent
        && live_agent is Conflict && paused is ReadPausedRoster;
    assert(ordered_reads); // checks revive_rollback_action_result as revive_rollback_action_result with revive_rollback_terminal_client::rollback_reads_the_current_row_before_trying_early_replay in revive_rollback_terminal::rollback_start_and_reads_preserve_the_exact_order
}

fn carries_the_same_issued_key_or_unknown_mint(
    issuer: String, key: String, mint: String, digest: String,
) {
    let ghost expected_key = ReviveRollbackRevocation::Key {
        provider_identity: issuer, provider_key_id: key,
    };
    let ghost expected_mint = ReviveRollbackRevocation::Mint {
        mint_op_id: mint, provider_identity: issuer, request_digest: digest,
    };
    let missing = revive_rollback_revocation(10, ReviveIssuanceDisposition::NoDispatch);
    let key = revive_rollback_revocation(11, ReviveIssuanceDisposition::Accepted {
        provider_identity: issuer.clone(), provider_key_id: key,
    });
    let mint = revive_rollback_revocation(12, ReviveIssuanceDisposition::Unknown {
        mint_op_id: mint, provider_identity: issuer, request_digest: digest,
    });
    let ghost exact_targets = missing is None && key == Some((11, expected_key))
        && mint == Some((12, expected_mint));
    assert(exact_targets); // checks revive_rollback_revocation_result as revive_rollback_revocation_result with revive_rollback_terminal_client::carries_the_same_issued_key_or_unknown_mint in revive_rollback_terminal::revocation_preserves_identity_and_generation
}

fn applied_rollback_keeps_order_and_every_agent() {
    use ReviveRollbackCompanion as Write;

    let agents: &[u64] = &[1, 2, 3];
    assert(agents@.len() == 3);
    let plan = revive_rollback_companions(Confirmed::Applied(()), Some(17u64), agents, 23u64);
    let no_debt = revive_rollback_companions(Confirmed::Applied(()), None::<u64>, &[] as &[u64], 29u64);
    let replay = revive_rollback_companions(Confirmed::Replayed(()), Some(17u64), agents, 23u64);
    let stale = revive_rollback_companions(Confirmed::StaleFence, Some(17u64), agents, 23u64);
    let superseded = revive_rollback_companions(Confirmed::Superseded, Some(17u64), agents, 23u64);
    assert(no_debt matches Ok(steps) && steps@.len() == 3
        && steps@[0] is SettleTrigger && steps@[1] is RecordUsage
        && steps@[2] is AppendEvent);
    assert(replay == Err(Confirmed::Replayed(())) && stale == Err(Confirmed::StaleFence)
        && superseded == Err(Confirmed::Superseded));
    let ghost complete_plan = match &plan {
        Ok(steps) => steps@.len() == 7
            && steps@[0] == Write::Revoke(17u64) && steps@[1] is SettleTrigger
            && steps@[2] == Write::SettleAgent(&agents@[0])
            && steps@[3] == Write::SettleAgent(&agents@[1])
            && steps@[4] == Write::SettleAgent(&agents@[2])
            && steps@[5] is RecordUsage && steps@[6] == Write::AppendEvent(23u64),
        Err(_) => plan is Ok,
    };
    assert(complete_plan); // checks revive_rollback_companions_result as revive_rollback_companions_result with revive_rollback_terminal_client::applied_rollback_keeps_order_and_every_agent in revive_rollback_terminal::applied_rollback_keeps_order_and_every_agent
}

}
