use cma_api_rest::{
    agent_admission_rules::{
        agent_accepted_body, agent_body_intake, agent_command_step, agent_completion,
        agent_direct_refusal, agent_direct_reply, agent_fenced_reply, agent_folded_read_reservation,
        agent_folded_reply, agent_lookup_before_admit, agent_outer_completion, agent_receipt_step,
        AgentBodyIntake, AgentCommandStep, AgentCompletion, AgentReceiptStep, DirectAdmissionOutcome,
        DirectAdmissionReply, FencedAdmissionReply, FoldedAdmission, FoldedRefusalKind,
    },
    idempotency_guard::IdempotencyGuard,
    IdempotencyProblem,
};
use vstd::prelude::*;

verus! {

pub fn check_agent_receipt_step(response: u8, command: u16, authority: u32) {
    let replay = IdempotencyGuard::<u8, u16, u8>::Replay(response);
    let fenced = agent_receipt_step(Ok(replay), Some(command), Some(authority));
    assert(fenced == AgentReceiptStep::Refence(response, command, authority)); // checks agent_receipt_step_rule with agent_admission_client::check_agent_receipt_step in legacy_agent_receipt_rechecks_the_original_submission

    let fresh = agent_receipt_step::<u8, u16, u8, u16, u32>(
        Ok(IdempotencyGuard::Unkeyed), Some(command), None,
    );
    let reauthorized = agent_receipt_step::<u8, u16, u8, u16, u32>(
        Err(response), Some(command), None,
    );
    let returned = agent_receipt_step::<u8, u16, u8, u16, u32>(
        Err(response), None, Some(authority),
    );
    assert(fresh == AgentReceiptStep::Continue(IdempotencyGuard::Unkeyed));
    assert(reauthorized == AgentReceiptStep::Reauthorize(response, command));
    assert(returned == AgentReceiptStep::Return(response));
}

pub fn check_agent_command_step(refusal: IdempotencyProblem, decoder: u8, command: u16) {
    let guard = IdempotencyGuard::<u8, u16, u32>::Fenced(refusal);
    let refused = agent_command_step::<_, _, _, u16, _>(guard, Err(decoder));
    assert(refused == AgentCommandStep::ReturnFence(refusal)); // checks agent_command_step_rule with agent_admission_client::check_agent_command_step in legacy_agent_decoder_cannot_overwrite_a_fenced_operation

    let guard = IdempotencyGuard::<u8, u16, u32>::Unkeyed;
    let failed = agent_command_step::<_, _, _, u16, _>(guard, Err(decoder));
    let ready = agent_command_step(
        IdempotencyGuard::<u8, u16, u32>::Unkeyed, Ok::<_, u8>(command),
    );
    assert(failed == AgentCommandStep::FinishDecodeRefusal(IdempotencyGuard::Unkeyed, decoder));
    assert(ready == AgentCommandStep::Execute(IdempotencyGuard::Unkeyed, command));
}

pub fn check_agent_lookup_before_admit(store: u8, claim: u16) {
    let expired = IdempotencyGuard::<u8, u16, u32>::Acquired {
        store, claim, replaced_expired: true,
    };
    let lookup = agent_lookup_before_admit(&expired);
    assert(lookup); // checks agent_lookup_before_admit_rule with agent_admission_client::check_agent_lookup_before_admit in legacy_agent_admission_looks_up_only_expired_replacements
    let original = IdempotencyGuard::<u8, u16, u32>::Acquired {
        store, claim, replaced_expired: false,
    };
    let unkeyed = IdempotencyGuard::<u8, u16, u32>::Unkeyed;
    let regular = agent_lookup_before_admit(&original);
    let no_key = agent_lookup_before_admit(&unkeyed);
    assert(!regular && !no_key);
}

pub fn check_agent_body_intake(body: u8, error: u16, caller: u32, service: u64) {
    let check = agent_body_intake::<u8, _, _, _>(Err(error), Some(caller), Some(service));
    assert(check == AgentBodyIntake::CheckStanding(error, caller, service)); // checks agent_body_intake_rule with agent_admission_client::check_agent_body_intake in legacy_agent_decode_refusal_checks_standing_only_with_both_inputs
    let refusal = agent_body_intake::<u8, _, _, u64>(Err(error), Some(caller), None);
    let decoded = agent_body_intake(Ok::<_, u16>(body), Some(caller), Some(service));
    assert(refusal == AgentBodyIntake::RefuseDecode(error));
    assert(decoded == AgentBodyIntake::DecodeSucceeded(body));
}

pub fn check_agent_accepted_body() {
    let message = agent_accepted_body(true);
    assert(message == Some(true)); // checks agent_accepted_body_rule with agent_admission_client::check_agent_accepted_body in legacy_agent_message_alone_has_the_original_queued_body
    let control = agent_accepted_body(false);
    assert(control.is_none());
}

pub fn check_agent_folded_read_reservation(kind: FoldedRefusalKind) {
    let other = agent_folded_read_reservation(FoldedRefusalKind::Other, false);
    assert(!other); // checks agent_folded_read_reservation_rule with agent_admission_client::check_agent_folded_read_reservation in legacy_agent_folded_reservation_is_read_only_for_eligible_refusals
    let authority = agent_folded_read_reservation(FoldedRefusalKind::Authority, false);
    let input = agent_folded_read_reservation(FoldedRefusalKind::Input, false);
    let model = agent_folded_read_reservation(FoldedRefusalKind::ModelMismatch, false);
    let explicit_fallback = agent_folded_read_reservation(kind, true);
    assert(authority && input && model);
    assert(!explicit_fallback);
}

pub fn check_agent_folded_reply(response: u16, error: u32) {
    let later_refusal = agent_folded_reply(response, FoldedAdmission::Failed {
        error, fallback_reported: false, reservation_attempted: Some(true),
    });
    assert(later_refusal == Err(error)); // checks agent_folded_reply_rule with agent_admission_client::check_agent_folded_reply in legacy_agent_folded_admission_keeps_sealed_reply_fallback_and_refusal
    let sealed = agent_folded_reply(response, FoldedAdmission::<u32>::Succeeded { sealed: true });
    let unsealed = agent_folded_reply(response, FoldedAdmission::<u32>::Succeeded { sealed: false });
    let early = agent_folded_reply(response, FoldedAdmission::Failed {
        error, fallback_reported: false, reservation_attempted: Some(false),
    });
    let explicit = agent_folded_reply(response, FoldedAdmission::Failed {
        error, fallback_reported: true, reservation_attempted: None,
    });
    assert(sealed == Ok(Some(response)));
    assert(unsealed == Ok(None) && early == Ok(None) && explicit == Ok(None));
}

pub fn check_agent_completion(response: u8, outcome: u16, error: u32) {
    let failed = agent_completion(Err(error), Some((response, outcome, false)));
    assert(failed == AgentCompletion::LeaveRecoverable(error)); // checks agent_completion_rule with agent_admission_client::check_agent_completion in legacy_agent_completion_keeps_admission_failure_recoverable
    let sealed = agent_completion(Ok::<(), u32>(()), Some((response, outcome, true)));
    let encoded = agent_completion(Ok::<(), u32>(()), Some((response, outcome, false)));
    let unencoded = agent_completion::<u8, u16, u32>(Ok(()), None);
    assert(sealed == AgentCompletion::AlreadySealed(response));
    assert(encoded == AgentCompletion::RecordEncoded(response, outcome));
    assert(unencoded == AgentCompletion::RecordAcknowledgement);
}

pub fn check_agent_direct_reply(reply: u16, error: u32) {
    let failed = agent_direct_reply(reply, Err(error));
    assert(failed == DirectAdmissionReply::CheckStanding(error)); // checks agent_direct_reply_rule with agent_admission_client::check_agent_direct_reply in legacy_agent_direct_admission_preserves_distinct_outcomes

    let committed = agent_direct_reply::<_, u32>(reply, Ok(DirectAdmissionOutcome::Committed));
    let deletion = agent_direct_reply::<_, u32>(
        reply, Ok(DirectAdmissionOutcome::AccountDeletionInProgress),
    );
    let fallback = agent_direct_reply::<_, u32>(reply, Ok(DirectAdmissionOutcome::Fallback));
    assert(committed == DirectAdmissionReply::Acknowledge(reply));
    assert(deletion == DirectAdmissionReply::AccountDeletionInProgress);
    assert(fallback == DirectAdmissionReply::Fallback);
}

pub fn check_agent_direct_refusal(admission: u32, standing: u32) {
    let refusal = agent_direct_refusal(admission, Err(standing));
    assert(refusal == standing); // checks agent_direct_refusal_rule with agent_admission_client::check_agent_direct_refusal in legacy_agent_standing_refusal_takes_precedence_after_direct_failure
    let current = agent_direct_refusal(admission, Ok(()));
    assert(current == admission);
}

pub fn check_agent_fenced_reply(fence: IdempotencyProblem, receipt: u8, error: u32) {
    let refusal = agent_fenced_reply::<u8, _>(IdempotencyProblem::Reused, Err(error));
    assert(refusal == FencedAdmissionReply::RefuseLookup(error)); // checks agent_fenced_reply_rule with agent_admission_client::check_agent_fenced_reply in legacy_agent_fence_acknowledges_only_an_authorized_retained_receipt
    let found = agent_fenced_reply::<_, u32>(IdempotencyProblem::RecoveryRequired, Ok(Some(receipt)));
    let ghost original = fence;
    let absent = agent_fenced_reply::<u8, u32>(fence, Ok(None));
    assert(found == FencedAdmissionReply::Acknowledge);
    assert(absent == FencedAdmissionReply::ReturnFence(original));
}

pub fn check_agent_outer_completion(claim: u16, outcome: u16, digest: u32) {
    let ready = agent_outer_completion(&claim, &outcome, Ok::<_, u8>(digest));
    assert(ready == Some((&claim, &outcome, digest))); // checks agent_outer_completion_rule with agent_admission_client::check_agent_outer_completion in legacy_agent_outer_completion_uses_the_original_claim_and_outcome
    let refused = agent_outer_completion::<_, _, u32, _>(&claim, &outcome, Err(1u8));
    assert(refused.is_none());
}

}
