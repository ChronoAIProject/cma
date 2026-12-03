use super::*;

pub(super) fn turn_admitted(e: &Evidence<'_>) -> Check {
    let primary = e.subject(SubjectRole::Primary)?;
    let command = observe(primary.operation_ref.as_ref(), "turn_command")?;
    let before = actual::primary(e, Domain::M, Stage::Before)?;
    let settled = actual::primary(e, Domain::M, Stage::Settled)?;
    let turn = actual::tuple(settled, "turn_identity")?;
    let commands_before = actual::ids(before, "command_ids")?;
    let commands_after = actual::ids(settled, "command_ids")?;
    require(
        turn.len() == 3
            && turn[0] == command
            && turn[1] == &primary.resource_ref
            && commands_after
                .difference(&commands_before)
                .copied()
                .eq([command]),
        "original_turn_command",
    )?;
    actual::runner_event(e, "dispatch", command)?;
    actual::runner_event(e, "durable_admitted", command)?;
    let observed = e.event("durable_admitted")?;
    let joined = actual::tuple(settled, "admission_receipt")?;
    let runner_receipt = observe(
        e.result.sample.facts.get("admission_receipt_sha256"),
        "admission_receipt_sha256",
    )?;
    let FactValue::Id(receipt) = &runner_receipt.value else {
        return Err(Rejection::Contradicted("admission_receipt_sha256"));
    };
    require(
        joined == [command, &primary.resource_ref]
            && runner_receipt.witness == observed.witness
            && Sha::new(receipt.as_str()).is_ok()
            && receipt == actual::id(settled, "admission_receipt_sha256")?,
        "durable_admission_receipt",
    )
}

pub(super) fn turn_interrupt(e: &Evidence<'_>, variant: &str) -> Check {
    e.count_is("command_effect_count", 1)?;
    e.count_is("interrupted_event_count", 1)?;
    e.count_is("tool_pid_count_after", 0)?;
    e.count_is("post_cutoff_tokens", 0)?;
    e.state_is("agent_state_after", "ready")?;
    authority_state(e, "agent_state", "ready")?;
    e.flag_is("same_session", true)?;
    e.flag_is("next_response_ok", true)?;
    let target = observe(e.id("target_turn_ref"), "target_turn_ref")?;
    require(
        e.event("turn_interrupted")?
            .witness
            .artifact
            .locator
            .as_ref()
            .is_some_and(|id| id.as_str() == target),
        "target_turn_ref",
    )?;
    let subject = e.subject(SubjectRole::Primary)?;
    let cancellation = observe(subject.operation_ref.as_ref(), "turn_cancellation")?;
    let before = actual::primary(e, Domain::M, Stage::Before)?;
    let terminal = actual::primary(e, Domain::M, Stage::Terminal)?;
    let after = actual::primary(e, Domain::M, Stage::Followup)?;
    let runtime_before = actual::primary(e, Domain::R, Stage::Before)?;
    let runtime_settled = actual::primary(e, Domain::R, Stage::Settled)?;
    let runtime_after = actual::primary(e, Domain::R, Stage::Followup)?;
    let original = actual::tuple(before, "turn_identity")?;
    let [command, turn, session] = original.as_slice() else {
        return Err(Rejection::Contradicted("original_turn_identity"));
    };
    require(
        turn.as_str() == target
            && *turn == &subject.resource_ref
            && *command != cancellation
            && actual::ids(before, "command_ids")?.contains(command)
            && actual::ids(runtime_before, "session_ids")?.contains(session),
        "original_turn_identity",
    )?;
    actual::runner_event(e, "interrupt_dispatch", cancellation)?;
    actual::event_matches(e, "turn_interrupted", terminal, "cancelled_turn_identity")?;
    actual::event_matches(e, "agent_ready", terminal, "agent_state")?;
    require(
        actual::tuple(terminal, "cancelled_turn_identity")?
            == [*command, *turn, *session, cancellation]
            && actual::id(terminal, "agent_state")?.as_str() == "ready"
            && actual::number(terminal, "interrupted_event_count")? == 1
            && actual::number(terminal, "log_seq_head")? > 0,
        "cancelled_turn_identity",
    )?;
    require(
        actual::number(after, "post_cutoff_tokens")? == 0
            && actual::tuple(after, "old_turn_cutoff_identity")? == [*turn, cancellation]
            && actual::number(after, "cutoff_log_seq")?
                == actual::number(terminal, "log_seq_head")?,
        "old_turn_output_cutoff",
    )?;
    require(
        actual::number(runtime_settled, "tool_pid_count")? == 0
            && actual::number(runtime_after, "tool_pid_count")? == 0,
        "settled_tool_processes",
    )?;
    let next = actual::tuple(after, "next_turn_identity")?;
    let [next_command, next_turn, next_session] = next.as_slice() else {
        return Err(Rejection::Contradicted("next_turn_identity"));
    };
    require(
        next_command != command
            && next_turn != turn
            && next_session == session
            && actual::ids(after, "command_ids")?.contains(next_command)
            && actual::ids(runtime_after, "session_ids")?.contains(next_session)
            && actual::id(after, "next_turn_state")?.as_str() == "completed",
        "next_turn_identity",
    )?;
    actual::event_matches(e, "next_turn_completed", after, "next_turn_identity")?;
    let next_after_interrupt = sample_latency(
        &e.event("turn_interrupted")?.at,
        &e.event("next_turn_completed")?.at,
        e.clocks,
    )
    .map_err(|_| Rejection::Contradicted("next_turn_order"))?;
    verdict(next_after_interrupt.strictly_ordered(), "next_turn_order")?;
    if variant == "turn_mid_tool_interrupt" {
        e.flag_is("tool_active_before", true)?;
        require(
            actual::number(runtime_before, "tool_pid_count")? > 0
                && actual::id(runtime_before, "active_tool_turn_ref")? == *turn,
            "tool_active_for_original_turn",
        )?;
        latency_check(
            e,
            "interrupt",
            Mark::InterruptDispatch,
            Mark::TurnInterruptedAndReady,
            Some(1_500),
        )?;
    }
    Ok(())
}
