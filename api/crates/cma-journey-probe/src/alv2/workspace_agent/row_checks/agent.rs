use super::*;

pub(super) fn retained_context(e: &Evidence<'_>) -> Check {
    let before = observe(
        e.record(SubjectRole::Primary, Domain::R, Stage::Before),
        "runtime_before",
    )?;
    let after = observe(
        e.record(SubjectRole::Primary, Domain::R, Stage::Settled),
        "runtime_settled",
    )?;
    verdict(
        reconcile::retained(before, after, &["home_ref", "conversation_sha256"]),
        "retained_context",
    )
}

pub(super) fn stopped(e: &Evidence<'_>, case: &PlanCase) -> Check {
    let variant = case.variant.as_str();
    e.state_is("agent_state_after", "stopped")?;
    e.count_is("post_stop_pid_count", 0)?;
    e.count_is("unfinished_after_stop", 0)?;
    require(
        observe(
            e.count("writer_size_before_followup"),
            "writer_size_before_followup",
        )? == observe(
            e.count("writer_size_after_followup"),
            "writer_size_after_followup",
        )?,
        "writer_stays_quiescent",
    )?;
    physical_before_terminal(e)?;
    retained_context(e)?;
    let subject = e.subject(SubjectRole::Primary)?;
    let stop = observe(subject.operation_ref.as_ref(), "stop_operation")?;
    let before = actual::primary(e, Domain::M, Stage::Before)?;
    let terminal = actual::primary(e, Domain::M, Stage::Terminal)?;
    let settled = actual::primary(e, Domain::M, Stage::Settled)?;
    let unfinished = actual::ids(before, "unfinished_command_ids")?;
    let stopped_commands = actual::ids(terminal, "interrupted_command_ids")?;
    require(
        actual::id(terminal, "agent_state")?.as_str() == "stopped"
            && actual::tuple(terminal, "stop_identity")? == [&subject.resource_ref, stop]
            && actual::ids(terminal, "unfinished_command_ids")?.is_empty()
            && actual::ids(settled, "unfinished_command_ids")?.is_empty()
            && unfinished == stopped_commands
            && unfinished.is_subset(&actual::ids(terminal, "command_ids")?),
        "atomic_command_settlement",
    )?;
    for key in [
        "stop_identity",
        "agent_state",
        "interrupted_command_ids",
        "unfinished_command_ids",
    ] {
        actual::event_matches(e, "terminal", terminal, key)?;
    }
    let baseline = actual::primary(e, Domain::R, Stage::Before)?;
    let physical = actual::primary(e, Domain::R, Stage::Terminal)?;
    let runtime_settled = actual::primary(e, Domain::R, Stage::Settled)?;
    let followup = actual::primary(e, Domain::R, Stage::Followup)?;
    require(
        actual::tuple(physical, "stop_process_scope")? == [&subject.resource_ref, stop],
        "stop_process_scope",
    )?;
    actual::event_matches(e, "physical_quiescence", physical, "stop_process_scope")?;
    let first_prompt = variant.starts_with("stop_first_");
    if !first_prompt {
        require(
            actual::number(runtime_settled, "live_pid_count")? == 0,
            "runtime_process_zero_after_stop",
        )?;
    }
    for record in [physical, followup] {
        require(
            actual::number(record, "live_pid_count")? == 0,
            "runtime_process_zero_after_stop",
        )?;
        require(
            actual::id(baseline, "home_ref")? == actual::id(record, "home_ref")?,
            "retained_agent_home",
        )?;
    }
    if variant == "stop_background_activity" {
        require(
            actual::number(baseline, "live_pid_count")? > 0,
            "background_process_observed",
        )?;
    }
    let size = actual::number(physical, "marker_size_bytes")?;
    let marker = actual::id(physical, "marker_sha256")?;
    require(
        Sha::new(marker.as_str()).is_ok()
            && size == actual::number(followup, "marker_size_bytes")?
            && Some(size) == e.count("writer_size_before_followup")
            && Some(size) == e.count("writer_size_after_followup")
            && marker == actual::id(followup, "marker_sha256")?,
        "writer_stays_quiescent",
    )?;
    let followup_after_stop =
        sample_latency(&e.event("terminal")?.at, &followup.witness.at, e.clocks)
            .map_err(|_| Rejection::Contradicted("stop_before_followup"))?;
    verdict(
        followup_after_stop.strictly_ordered(),
        "stop_before_followup",
    )?;
    if first_prompt {
        let first = actual::id(before, "first_command_ref")?;
        require(
            stopped_commands.contains(first),
            "first_command_interrupted",
        )?;
        actual::runner_event(e, "first_prompt_admitted", first)?;
        first_prompt_restart(e, case, subject, stop)?;
        let restart_after_followup = sample_latency(
            &followup.witness.at,
            &e.event("restart_ready")?.at,
            e.clocks,
        )
        .map_err(|_| Rejection::Contradicted("restart_after_stop_followup"))?;
        verdict(
            restart_after_followup.strictly_ordered(),
            "restart_after_stop_followup",
        )?;
        require(
            !e.result
                .sample
                .attempts
                .iter()
                .any(|attempt| attempt.http_status == Some(409)),
            "restart_http_409_count",
        )?;
        e.count_is("restart_http_409_count", 0)?;
        let context = actual::id(baseline, "conversation_sha256")?;
        require(
            Sha::new(context.as_str()).is_ok()
                && Some(context.as_str()) == e.id("context_sha256_before")
                && Some(context.as_str()) == e.id("context_sha256_after"),
            "restart_preserves_context",
        )?;
        authority_state(e, "agent_state", "ready")
    } else {
        authority_state(e, "agent_state", "stopped")
    }
}

fn first_prompt_restart(e: &Evidence<'_>, case: &PlanCase, agent: &Subject, stop: &Id) -> Check {
    let restart = e.subject(SubjectRole::AffectedOperation)?;
    let restart_op = observe(restart.operation_ref.as_ref(), "restart_operation")?;
    let fingerprint = observe(
        restart.original_request_sha256.as_ref(),
        "restart_request_fingerprint",
    )?;
    require(
        restart.parent_ref.as_ref() == Some(&agent.subject_ref)
            && restart.owner_ref == agent.owner_ref
            && restart.resource_ref == agent.resource_ref
            && restart_op != stop,
        "restart_identity",
    )?;
    let stop_attempt = http_attempt(e, agent, stop, "stop_dispatch", "stop_returned")?;
    let restart_attempt = http_attempt(
        e,
        restart,
        restart_op,
        "restart_dispatch",
        "restart_returned",
    )?;
    require(
        stop_attempt.witness.source_ref == restart_attempt.witness.source_ref,
        "first_prompt_runner",
    )?;
    // Allow one frozen observation gap between the Stop response and the next send.
    require(
        e.interval("stop_to_restart", "stop_returned", "restart_dispatch")?
            <= case.max_observation_gap_ns.get(),
        "stop_to_restart",
    )?;
    let receipt = observe(restart_attempt.receipt_sha256.as_ref(), "restart_receipt")?;
    let terminal = actual::record(e, restart, Domain::M, Stage::Terminal)?;
    actual::event_matches(e, "restart_admitted", terminal, "restart_admission")?;
    actual::event_matches(e, "restart_ready", terminal, "restart_terminal")?;
    let admission = actual::tuple(terminal, "restart_admission")?;
    let outcome = actual::tuple(terminal, "restart_terminal")?;
    require(
        restart_attempt.request_sha256.as_ref() == Some(fingerprint)
            && matches!(admission.as_slice(), [target, op, request, digest]
                if *target == &agent.resource_ref && *op == restart_op
                    && request.as_str() == fingerprint.as_str()
                    && digest.as_str() == receipt.as_str())
            && matches!(outcome.as_slice(), [target, op, digest, state]
                if *target == &agent.resource_ref && *op == restart_op
                    && digest.as_str() == receipt.as_str() && state.as_str() == "ready"),
        "restart_receipt",
    )?;
    for (start, end) in [
        ("restart_dispatch", "restart_admitted"),
        ("restart_admitted", "restart_returned"),
        ("restart_admitted", "restart_ready"),
    ] {
        let elapsed = sample_latency(&e.event(start)?.at, &e.event(end)?.at, e.clocks)
            .map_err(|_| Rejection::Contradicted("restart_order"))?;
        verdict(elapsed.strictly_ordered(), "restart_order")?;
    }
    require(
        e.interval("restart_e2e", "restart_dispatch", "restart_ready")? <= 45_000_000_000,
        "restart_cap",
    )
}

fn http_attempt<'a>(
    e: &'a Evidence<'_>,
    subject: &Subject,
    operation: &Id,
    dispatch: &'static str,
    returned: &'static str,
) -> Result<&'a Attempt, Rejection> {
    actual::runner_event(e, dispatch, operation)?;
    actual::runner_event(e, returned, operation)?;
    let start = e.event(dispatch)?;
    let end = e.event(returned)?;
    let attempt = observe(
        e.result
            .sample
            .attempts
            .iter()
            .filter(|attempt| attempt.subject_ref == subject.subject_ref)
            .min_by_key(|attempt| attempt.ordinal),
        "first_prompt_http_attempt",
    )?;
    require(
        attempt.witness.source == Source::Runner
            && attempt.witness.source_ref == start.witness.source_ref
            && attempt.witness.source_ref == end.witness.source_ref
            && attempt.witness.artifact.locator.as_ref() == Some(operation)
            && attempt.dispatch == start.at
            && attempt.finished.as_ref() == Some(&end.at)
            && start.at.clock_id == end.at.clock_id
            && attempt.resource_refs.contains(&subject.resource_ref)
            && attempt.outcome == AttemptOutcome::Response
            && matches!(attempt.http_status, Some(200..=299)),
        "first_prompt_http_attempt",
    )?;
    let elapsed = sample_latency(&start.at, &end.at, e.clocks)
        .map_err(|_| Rejection::Contradicted("first_prompt_http_attempt"))?;
    verdict(elapsed.strictly_ordered(), "first_prompt_http_attempt")?;
    Ok(attempt)
}
