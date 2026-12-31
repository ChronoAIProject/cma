use cma_conversation_service::operation_admission::rules::*;
use cma_conversation_types::sandbox::agent_io::AgentInputOrder;
use cma_conversation_types::sandbox::AgentApprovalDecision;
use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;
use cma_sandbox_domain::{agent_operation_error::AgentOperationError, capabilities::RuntimeCapability};
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn runtime_approval_keeps_its_exact_decision(decision: AgentApprovalDecision) {
    let declined = approval_runtime_value(AgentApprovalDecision::Deny, 19u32, 23u32, 37u32);
    assert(declined == 23); // checks approval_runtime_value_rule with operation_admission_client::runtime_approval_keeps_its_exact_decision in operation_admission::runtime_approval_preserves_all_three_choices
    let allowed = approval_runtime_value(AgentApprovalDecision::Allow, 19u32, 23u32, 37u32);
    assert(allowed == 19);
    let aborted = approval_runtime_value(AgentApprovalDecision::Abort, 19u32, 23u32, 37u32);
    assert(aborted == 37);
    let actual = approval_runtime_value(decision, 19u32, 23u32, 37u32);
    assert(decision is Deny ==> actual == 23);
}

pub fn check_operation_agent_read<A>(observed: Option<A>) {
    let found = operation_agent_read(Some(43u64));
    assert(found == Ok(43)); // checks operation_agent_read_rule with operation_admission_client::check_operation_agent_read in operation_admission::operation_agent_read_preserves_the_stored_value_or_absence
    let absent = operation_agent_read(None::<u64>);
    assert(absent is Err);
    let actual = operation_agent_read(observed);
    assert(match actual { Ok(agent) => observed == Some(agent), Err(()) => observed is None });
}

pub fn check_trigger_readiness_current(remaining: Option<u128>) {
    let just_before = trigger_readiness_current(Some(1));
    assert(just_before); // checks trigger_readiness_current_rule with operation_admission_client::check_trigger_readiness_current in operation_admission::trigger_claim_requires_a_current_ready_agent_without_dispatch
    let deadline = trigger_readiness_current(Some(0));
    assert(!deadline);
    let elapsed = trigger_readiness_current(None);
    assert(!elapsed);
    let current = trigger_readiness_current(remaining);
    assert(current <==> (match remaining { Some(nanos) => nanos > 0, None => false }));
}

pub fn check_trigger_ready_without_dispatch<D>(status: AgentStatus, dispatch: Option<D>) {
    let ready = trigger_ready_without_dispatch(AgentStatus::Ready, None::<u64>);
    assert(ready); // checks trigger_ready_without_dispatch_rule with operation_admission_client::check_trigger_ready_without_dispatch in operation_admission::trigger_claim_requires_a_current_ready_agent_without_dispatch
    let dispatched = trigger_ready_without_dispatch(AgentStatus::Ready, Some(17u64));
    assert(!dispatched);
    let busy = trigger_ready_without_dispatch(AgentStatus::Working, None::<u64>);
    assert(!busy);
    let actual = trigger_ready_without_dispatch(status, dispatch);
    assert(actual <==> (status is Ready) && dispatch is None);
}

pub fn check_control_dispatch_result<R>(receipt: Option<R>) {
    let exact = control_dispatch_result(Some(73u64));
    assert(exact == Ok(73)); // checks control_dispatch_result_rule with operation_admission_client::check_control_dispatch_result in operation_admission::control_dispatch_requires_the_original_receipt
    let queued = control_dispatch_result(None::<u64>);
    assert(match queued {
        Err(detail) => detail@ == "a control or linear input was incorrectly queued"@,
        Ok(_) => false,
    });
    let actual = control_dispatch_result(receipt);
    assert(match actual {
        Ok(original) => receipt == Some(original),
        Err(detail) => receipt is None && detail@ == "a control or linear input was incorrectly queued"@,
    });
}

pub fn check_recover_runtime_attachment<C>(claim: Option<C>, refusal: AttachmentRefusal) {
    let stale = recover_runtime_attachment(Some(1u64), AttachmentRefusal::StaleGeneration);
    assert(stale); // checks recover_runtime_attachment_rule with operation_admission_client::check_recover_runtime_attachment in operation_admission::only_claimed_missing_or_stale_attachments_recover
    let missing = recover_runtime_attachment(Some(1u64), AttachmentRefusal::Missing);
    assert(missing);
    let unclaimed = recover_runtime_attachment(None::<u64>, AttachmentRefusal::Missing);
    assert(!unclaimed);
    let unavailable = recover_runtime_attachment(Some(1u64), AttachmentRefusal::Unavailable);
    assert(!unavailable);
    let recover = recover_runtime_attachment(claim, refusal);
    assert(recover <==> (claim is Some) && (refusal is Missing || refusal is StaleGeneration));
}

pub fn check_positive_active_turn(turn: Option<u64>) {
    let valid = positive_active_turn(Some(21));
    assert(valid == Some(21u64)); // checks positive_active_turn_rule with operation_admission_client::check_positive_active_turn in operation_admission::active_turn_presence_and_usable_sequence_are_distinct
    let zero = positive_active_turn(Some(0));
    assert(zero is None);
    let absent = positive_active_turn(None);
    assert(absent is None);
    let actual = positive_active_turn(turn);
    assert(match actual {
        Some(sequence) => sequence > 0 && turn == Some(sequence),
        None => turn == None || turn == Some(0u64),
    });
}

pub fn check_no_recorded_turn(turn: Option<u64>) {
    let absent = no_recorded_turn(None);
    assert(absent); // checks no_recorded_turn_rule with operation_admission_client::check_no_recorded_turn in operation_admission::active_turn_presence_and_usable_sequence_are_distinct
    let zero = no_recorded_turn(Some(0));
    assert(!zero);
    let active = no_recorded_turn(Some(21));
    assert(!active);
    let observed = no_recorded_turn(turn);
    assert(observed <==> turn == None);
}

proof fn letter_is_nonblank()
    ensures exists|i: int| 0 <= i < "a"@.len() && !(#[trigger] "a"@[i]).is_whitespace(),
{
    reveal_strlit("a");
    assert(exists|i: int| 0 <= i < "a"@.len() && !(#[trigger] "a"@[i]).is_whitespace()) by {
        assert(!"a"@[0].is_whitespace());
    }
}

pub fn check_agent_text_content(text: &str) {
    proof { reveal_strlit(""); letter_is_nonblank(); }
    let blank = agent_text_content("");
    assert(!blank); // checks agent_text_content_rule with operation_admission_client::check_agent_text_content in operation_admission::runtime_and_message_require_exact_content
    let present = agent_text_content("a");
    assert(present);
    let actual = agent_text_content(text);
    assert(actual ==> text@.len() > 0);
}

pub fn check_agent_message_valid(text: &str, limit: usize) {
    proof { reveal_strlit("a"); letter_is_nonblank(); is_ascii_spec_bytes("a"); }
    let exact = agent_message_valid("a", 1);
    assert(exact); // checks agent_message_valid_rule with operation_admission_client::check_agent_message_valid in operation_admission::runtime_and_message_require_exact_content
    let too_long = agent_message_valid("a", 0);
    assert(!too_long);
    let actual = agent_message_valid(text, limit);
    assert(actual ==> text.spec_bytes().len() <= limit && text@.len() > 0);
}

pub fn check_runtime_coordinates(conversation: Option<&str>, generation: Option<u64>) {
    proof { letter_is_nonblank(); }
    let missing = runtime_coordinates(None, None);
    assert(missing == Err(MissingRuntime::Conversation)); // checks runtime_coordinates_rule with operation_admission_client::check_runtime_coordinates in operation_admission::runtime_and_message_require_exact_content
    let invalid = runtime_coordinates(Some("a"), Some(0));
    assert(invalid == Err(MissingRuntime::Generation));
    let valid = runtime_coordinates(Some("a"), Some(17));
    assert(valid == Ok(("a", 17)));
    let actual = runtime_coordinates(conversation, generation);
    assert(match actual { Ok((id, counter)) => conversation == Some(id) && generation == Some(counter) && counter > 0, Err(_) => true });
}

pub fn check_message_status(status: AgentStatus) {
    let ready = message_status(AgentStatus::Ready);
    assert(ready == Some(MessageStatus::Ready)); // checks message_status_rule with operation_admission_client::check_message_status in operation_admission::ordinary_message_admission_preserves_direct_and_queue_refusals
    let paused = message_status(AgentStatus::Paused);
    assert(paused == Some(MessageStatus::Paused));
    let refused = message_status(AgentStatus::Working);
    assert(refused is None);
    let result = message_status(status);
    assert(result is Some <==> status is Ready || status is Paused);
}

pub fn check_message_dispatch(status: MessageStatus, parent_queues: bool, funded: bool, entries: usize, task: bool) {
    let funding_wins = message_dispatch(MessageStatus::Paused, false, true, 1, true);
    assert(funding_wins is FundingCheckpoint); // checks message_dispatch_rule with operation_admission_client::check_message_dispatch in operation_admission::ordinary_message_admission_preserves_direct_and_queue_refusals
    let direct = message_dispatch(MessageStatus::Ready, false, true, 1, true);
    assert(direct is Direct);
    let metadata = message_dispatch(MessageStatus::Ready, true, false, 0, true);
    assert(metadata is QueueMetadata);
    let queued = message_dispatch(MessageStatus::Paused, false, false, 0, false);
    assert(queued is Queue);
    let result = message_dispatch(status, parent_queues, funded, entries, task);
    assert(result is Direct <==> status is Ready && !parent_queues);
    assert(result is Queue ==> !funded && entries == 0 && !task);
}

pub fn check_queue_admission<C>(claim: &C, count: usize, limit: usize) {
    let claimed = queue_admission(Some(claim), 64, 64);
    assert(claimed is RefuseClaim); // checks queue_admission_rule with operation_admission_client::check_queue_admission in operation_admission::paused_queue_preserves_refusal_and_limit
    let last = queue_admission::<C>(None, 63, 64);
    assert(last is Admit);
    let full = queue_admission::<C>(None, 64, 64);
    assert(full == QueueAdmission::Full(64));
    let actual = queue_admission::<C>(None, count, limit);
    assert(actual is Admit <==> count < limit);
}

pub fn check_command_evidence() {
    let event = command_evidence(CommandEvidence::ExternalEvent, Some(&"source"), None::<&u64>);
    assert(event is Err && event->Err_0@ == "external events require durable command execution"@); // checks command_evidence_rule with operation_admission_client::check_command_evidence in operation_admission::command_admission_preserves_evidence_and_order
    let task = command_evidence(CommandEvidence::TaskAcceptance, Some(&"task"), None::<&u64>);
    assert(task is Err && task->Err_0@ == "task acceptance requires durable admission"@);
    let ordinary = command_evidence(CommandEvidence::ExternalEvent, None::<&&str>, None::<&u64>);
    assert(ordinary is Ok);
    let captured = command_evidence(CommandEvidence::TaskAcceptance, Some(&"task"), Some(&7u64));
    assert(captured is Ok);
}

pub fn check_message_route(predecessor: Option<u64>) {
    let latest = message_route(AgentInputOrder::AfterLatestTurn { turn_sequence: 7 });
    assert(match latest { MessageRoute::Refuse(detail) => detail@ == "conditional input requires durable admission"@, _ => false }); // checks message_route_rule with operation_admission_client::check_message_route in operation_admission::command_admission_preserves_evidence_and_order
    let linear = message_route(AgentInputOrder::AfterTurn { turn_sequence: predecessor });
    assert(linear == MessageRoute::Linear(predecessor));
    let queued = message_route(AgentInputOrder::InterruptAfterTurn { turn_sequence: 12 });
    assert(queued is Submit);
}

pub fn check_active_turn(status: AgentStatus, allowed: &[AgentStatus], sequence: Option<u64>) {
    let denied = active_turn(AgentStatus::Ready, &[AgentStatus::Working], Some(8));
    assert(denied is RefuseStatus); // checks active_turn_rule with operation_admission_client::check_active_turn in operation_admission::operation_admission_keeps_refusal_precedence
    let present = active_turn(AgentStatus::Working, &[AgentStatus::Working], Some(8));
    assert(present == ActiveTurn::Current(8));
    let zero = active_turn(AgentStatus::Working, &[AgentStatus::Working], Some(0));
    assert(zero is NoTurn);
    let result = active_turn(status, allowed, sequence);
    assert(result is RefuseStatus ==> forall|i: int| 0 <= i < allowed@.len() ==> #[trigger] allowed@[i] != status);
}

pub fn check_first_message_reservation(boundary: FirstMessageBoundary, delivery: Option<FirstMessageDelivery>) {
    let confirmed = Some(FirstMessageDelivery::WriteConfirmed);
    let dispatch = first_message_reservation(FirstMessageBoundary::Dispatch, confirmed);
    assert(dispatch is None); // checks first_message_reservation_rule with operation_admission_client::check_first_message_reservation in operation_admission::operation_admission_keeps_refusal_precedence
    let terminal = first_message_reservation(FirstMessageBoundary::Terminal, confirmed);
    assert(terminal == confirmed);
    let queued = Some(FirstMessageDelivery::Queued);
    let unsettled = first_message_reservation(FirstMessageBoundary::Dispatch, queued);
    assert(unsettled == queued);
    let result = first_message_reservation(boundary, delivery);
    assert(result is Some ==> result == delivery);
}

pub fn check_operation_available(skills: &[AgentSkillInstallStatus], operation: Option<(u64, AgentOperationDelivery)>) {
    let fenced = Some((7, AgentOperationDelivery::DispatchFenced));
    let pending = operation_available(&[AgentSkillInstallStatus::Pending], fenced);
    assert(pending is SkillPending); // checks operation_available_rule with operation_admission_client::check_operation_available in operation_admission::operation_admission_keeps_refusal_precedence
    let current = operation_available(&[AgentSkillInstallStatus::Installed], fenced);
    assert(current == DispatchGate::InProgress(7));
    let recovered = operation_available(&[], Some((8, AgentOperationDelivery::RecoveryRequired)));
    assert(recovered == DispatchGate::RecoveryRequired(8));
    let result = operation_available(skills, operation);
    if let DispatchGate::InProgress(sequence) = result {
        assert(operation == Some((sequence, AgentOperationDelivery::DispatchFenced)));
    }
}


pub fn check_preferences_revision(current: u64, authorized: Option<u64>, requested: Option<u64>) {
    use cma_conversation_service::operation_admission::rules::preferences_revision;
    let exact = preferences_revision(8, Some(8), Some(8));
    assert(exact); // checks preferences_revision_rule with operation_admission_client::check_preferences_revision in operation_admission::settings_and_title_keep_the_original_revision_and_refusal_order
    let stale = preferences_revision(8, Some(7), Some(8));
    assert(!stale);
    let allowed = preferences_revision(current, authorized, requested);
    assert(allowed ==> authorized is None || authorized == Some(current));
    assert(allowed ==> requested is None || requested == Some(current));
}

pub fn check_preference_title() {
    use cma_conversation_service::operation_admission::rules::{preference_title, PreferenceTitle};
    let same = preference_title(Some("title"), "title", AgentStatus::Stopped, None, u64::MAX);
    assert(same == PreferenceTitle::Keep); // checks preference_title_rule with operation_admission_client::check_preference_title in operation_admission::settings_and_title_keep_the_original_revision_and_refusal_order
    let stale = preference_title(Some("old"), "title", AgentStatus::Stopped, None, u64::MAX);
    assert(stale == PreferenceTitle::StatusConflict);
    let changed = preference_title(Some("old"), "title", AgentStatus::Ready, Some(2), 8);
    assert(changed == PreferenceTitle::Write(9));
    let overflow = preference_title(Some("old"), "title", AgentStatus::Ready, Some(2), u64::MAX);
    assert(overflow == PreferenceTitle::Overflow);
}

pub fn check_interrupt_status(status: AgentStatus) {
    let resumed = interrupt_status(AgentStatus::WaitingApproval);
    assert(resumed == Some(AgentStatus::Working)); // checks interrupt_status_rule with operation_admission_client::check_interrupt_status in operation_admission::interrupt_resumes_only_from_waiting_approval
    let unchanged = interrupt_status(AgentStatus::Working);
    assert(unchanged is None);
    let checked = interrupt_status(status);
    assert(checked == Some(AgentStatus::Working) <==> status is WaitingApproval);
}

pub fn check_pending_approval(requested: &str, entries: &[Option<ApprovalEntry<'_>>]) {
    let first = ApprovalEntry { id: "request", action: Some("read"), detail: None, locator: Some("one") };
    let second = ApprovalEntry { id: "request", action: None, detail: Some("later"), locator: Some("two") };
    let selected = pending_approval("request", &[Some(first), Some(second)]);
    assert(selected == Some((first, true))); // checks pending_approval_rule with operation_admission_client::check_pending_approval in operation_admission::pending_approval_preserves_first_row_and_store_count
    let missing = pending_approval("request", &[None]);
    assert(missing is None);
    let alone = pending_approval("request", &[Some(first)]);
    assert(alone == Some((first, false)));
    if let Some((entry, remain)) = pending_approval(requested, entries) {
        assert(entry.id@ == requested@ && remain == (entries@.len() > 1));
    }
}

pub fn check_approval_requires_credit(decision: cma_conversation_types::sandbox::AgentApprovalDecision) {
    use cma_conversation_types::sandbox::AgentApprovalDecision;

    let denied = approval_requires_credit(AgentApprovalDecision::Deny);
    assert(denied); // checks approval_requires_credit_rule with operation_admission_client::check_approval_requires_credit in operation_admission::only_abort_bypasses_approval_credit
    let allowed = approval_requires_credit(AgentApprovalDecision::Allow);
    assert(allowed);
    let aborted = approval_requires_credit(AgentApprovalDecision::Abort);
    assert(!aborted);
    let required = approval_requires_credit(decision);
    assert(!required <==> decision is Abort);
}

pub fn check_claimed_message_effect(effect: Option<&u16>, claim: Option<&u64>) {
    let missing = claimed_message_effect(Some(&29u16), None::<&u64>);
    assert(missing is Err); // checks claimed_message_effect_rule with operation_admission_client::check_claimed_message_effect in operation_admission::message_effect_requires_its_original_claim
    let exact = claimed_message_effect(Some(&29u16), Some(&83u64));
    assert(exact == Ok(Some((&29u16, &83u64))));
    let absent = claimed_message_effect(None::<&u16>, Some(&83u64));
    assert(absent == Ok(None));
    let checked = claimed_message_effect(effect, claim);
    assert(checked is Err <==> effect is Some && claim is None);
    if let Ok(Some((request, admitted))) = checked {
        assert(effect == Some(request) && claim == Some(admitted));
    }
}

pub fn check_capability_operation_result(capability: RuntimeCapability) {
    let denied = capability_operation_result(Err(capability));
    assert(denied == Err(AgentOperationError::CapabilityUnsupported { capability })); // checks capability_operation_result_rule with operation_admission_client::check_capability_operation_result in operation_admission::capability_result_keeps_exact_refusal
    let granted = capability_operation_result(Ok(()));
    assert(granted == Ok(()));
    let missing_interrupt = capability_operation_result(Err(RuntimeCapability::Interrupt));
    assert(missing_interrupt == Err(AgentOperationError::CapabilityUnsupported {
        capability: RuntimeCapability::Interrupt,
    }));
}

pub fn approval_id_result_preserves_the_literal_refusal() {
    proof {
        reveal_strlit(" ");
        reveal_strlit("a");
        reveal_strlit("invalid agent.operation.intent");
        vstd::string::is_ascii_spec_bytes("a");
    }
    let refused = approval_id_operation_result(" ");
    assert(match refused { Err(AgentOperationError::InvalidRequest(detail)) => detail@ == "invalid agent.operation.intent"@, _ => false }); // checks approval_id_operation_result_rule with operation_admission_client::approval_id_result_preserves_the_literal_refusal in operation_admission::approval_id_refusal_keeps_original_text
    let accepted = approval_id_operation_result("a");
    assert(accepted is Ok);
}

}
