use cma_conversation_domain::log_projection::{
    failed_turn_prewrite, final_turn_answer, plan_agent_message_projection, plan_gap_projection, plan_native_retirement, plan_owner_projection, plan_queued_origin_effects, plan_response_evidence, plan_terminal_projection, plan_turn_title, select_native_projection, select_response_turn, select_usage_target, valid_completed_projection, valid_generation_projection, valid_issued_steering, valid_metadata_count, valid_metadata_pair, valid_native_open_generation, valid_observed_position, valid_observed_source, valid_pending_prewrite_position, valid_pending_prewrite_source, valid_projection_followups, valid_projection_head, valid_publication_head, valid_publication_stamps, valid_response_fact_positions, valid_retained_model, valid_retained_native_id, valid_steering_successor, valid_turn_fact_positions, valid_turn_metadata_target, validate_turn_fact_evidence, FirstMessageProjection, GapProjection, NativeProjection, NativeRetirement, OwnerProjection, PrewriteEvidence, ProjectionHead, PublicationHead, QueuedOriginEffect, ResponseEvidenceEffect as Effect, ResponseEvidenceEvent as Event, ResponseFactPositions, ResponseTurn, TerminalLogKind, TerminalProjectionOutcome, TurnFactEvidence, TurnFactOutcome, TurnFactPositions, TurnFactValidation, UsageTarget,
};

verus! {

pub fn check_agent_message_projection(
    active: Option<(u64, Option<u64>, Option<u64>)>, sequence: u64, content: &str,
) {
    let result = plan_agent_message_projection(active, sequence, content);
    let ownerless = plan_agent_message_projection(Some((3, None, Some(6))), 9, "x");
    let first = plan_agent_message_projection(Some((3, Some(4), None)), 9, "x");
    let later = plan_agent_message_projection(Some((3, Some(4), Some(6))), 9, "");
    proof {
        reveal_strlit("x");
        reveal_strlit("");
        assert("x"@[0] == 'x' && !'x'.is_whitespace());
    }
    let ghost exact = result is Some ==> (
        result->Some_0.turn == active->Some_0.0
        && result->Some_0.sequence == sequence
        && (active->Some_0.2 is Some
            ==> result->Some_0.first_assistant == active->Some_0.2->Some_0)
    );
    assert(exact && ownerless is None && first is Some && first->Some_0.first_assistant == 9 && first->Some_0.nonempty && later is Some && later->Some_0.first_assistant == 6 && !later->Some_0.nonempty); // checks agent_message_projection_rule with check_agent_message_projection in log_projection::agent_messages_need_owner_input_and_keep_the_first_position
}

pub fn check_owner_projection(
    active: Option<(u64, Option<u64>)>, steering: bool, queued: usize, limit: usize, sequence: u64,
) {
    let result = plan_owner_projection(active, steering, queued, limit, sequence);
    let last = plan_owner_projection(None, false, 63, 64, 9);
    let at_capacity = plan_owner_projection(None, true, 64, 64, 9);
    let first = plan_owner_projection(Some((7, None)), false, 64, 64, 9);
    let duplicate = plan_owner_projection(Some((7, Some(8))), false, 0, 64, 9);
    let fenced = plan_owner_projection(Some((7, Some(8))), true, 64, 64, 9);
    let ghost precise_queue = match result {
        OwnerProjection::Queue { sequence: source } =>
            active is None && queued < limit && source == sequence,
        OwnerProjection::QueueFull => active is None && queued >= limit,
        _ => active is Some,
    };
    assert(precise_queue && last == (OwnerProjection::Queue { sequence: 9 }) && at_capacity == OwnerProjection::QueueFull && first == (OwnerProjection::Initial { turn: 7, sequence: 9 }) && duplicate == OwnerProjection::Duplicate && fenced == (OwnerProjection::Steering { turn: 7, sequence: 9 })); // checks owner_projection_rule with check_owner_projection in log_projection::indexed_owner_rows_respect_capacity_and_steering_order
}

pub fn check_terminal_projection(
    active: Option<(u64, Option<u64>, u64)>, event_turn: u64, sequence: u64, stamp: &str, kind: TerminalLogKind<'_>,
) {
    let result = plan_terminal_projection(active, event_turn, sequence, stamp, kind);
    let complete = plan_terminal_projection(Some((7, Some(8), 0)), 7, 9, "stamp", TerminalLogKind::Completed);
    let gap = plan_terminal_projection(Some((7, Some(8), 2)), 7, 9, "stamp", TerminalLogKind::Completed);
    let interrupted = plan_terminal_projection(Some((7, Some(8), 2)), 7, 9, "stamp", TerminalLogKind::Interrupted);
    let ownerless = plan_terminal_projection(Some((7, None, 2)), 7, 9, "stamp", TerminalLogKind::Failed { class: "application", detail: "failure" });
    let failed = plan_terminal_projection(
        Some((7, Some(8), 2)), 7, 9, "stamp",
        TerminalLogKind::Failed { class: "application", detail: "failure" });
    let ghost fields = match failed {
        Some(plan) => match plan.outcome {
            TerminalProjectionOutcome::Failed { class, detail } =>
                class@ == "application"@ && detail@ == "failure"@ && plan.stamp@ == "stamp"@,
            _ => false,
        },
        None => false,
    };
    let other_turn = plan_terminal_projection(Some((6, Some(8), 0)), 7, 9, "stamp", TerminalLogKind::Completed);
    let ghost applies_to_exact_turn = result is Some ==> (
        active is Some && active->Some_0.0 == event_turn
        && active->Some_0.1 is Some && result->Some_0.end == sequence && result->Some_0.stamp@ == stamp@
    );
    assert(fields && applies_to_exact_turn && ownerless is None && other_turn is None && complete is Some && complete->Some_0.source_completed && complete->Some_0.outcome is Completed && gap is Some && gap->Some_0.source_completed && gap->Some_0.outcome == (TerminalProjectionOutcome::IncompleteOutput { lost_frames: 2 }) && interrupted is Some && !interrupted->Some_0.source_completed && interrupted->Some_0.outcome is Interrupted); // checks terminal_projection_rule with check_terminal_projection in log_projection::indexed_terminals_use_the_active_owner_turn_and_original_outcome
}

pub fn check_usage_target(
    active: Option<u64>, completed: Option<u64>, named: Option<u64>, input: u64, output: u64,
) {
    let target = select_usage_target(active, completed, named, input, output);
    let tie = select_usage_target(Some(5), Some(5), Some(5), 0, 0);
    let older = select_usage_target(Some(7), Some(5), Some(5), 6, 0);
    let missing = select_usage_target(Some(7), Some(5), Some(6), 0, 0);
    let totals = select_usage_target(Some(7), None, None, 0, 0);
    let tokens = select_usage_target(Some(7), None, None, 0, 1);
    let ghost exact = target is Active ==> named is Some && active == named;
    assert(exact && tie is Active && older is Completed && missing is TurnMissing && totals is TotalOnly && tokens is TurnTokensWithoutTurn); // checks usage_target_rule with check_usage_target in log_projection::indexed_usage_preserves_active_priority_and_refusals
}

pub fn check_issued_steering(operation: u64, row: u64, active: Option<(u64, Option<u64>)>) {
    let accepted = valid_issued_steering(operation, row, active);
    let owner = valid_issued_steering(8, 8, Some((6, Some(7))));
    let ownerless = valid_issued_steering(8, 8, Some((6, None)));
    let other = valid_issued_steering(7, 8, Some((6, Some(7))));
    assert((accepted ==> operation == row && active is Some && active->Some_0.1 is Some) && owner && !ownerless && !other); // checks issued_steering_rule with check_issued_steering in log_projection::indexed_steering_fence_needs_exact_operation_and_owner
}

pub fn check_turn_metadata_target(active: Option<(u64, Option<u64>)>, named: u64) {
    let accepted = valid_turn_metadata_target(active, named);
    let same = valid_turn_metadata_target(Some((6, None)), 6);
    let prior = valid_turn_metadata_target(Some((6, Some(7))), 6);
    let other = valid_turn_metadata_target(Some((5, None)), 6);
    assert((accepted ==> active is Some && active->Some_0.0 == named && active->Some_0.1 is None) && same && !prior && !other); // checks turn_metadata_target_rule with check_turn_metadata_target in log_projection::indexed_metadata_requires_the_original_unassigned_turn
}

pub fn check_gap_projection(
    native: Option<u64>, active: Option<(Option<u64>, u64)>, row: u64, frames: u64,
) {
    let plan = plan_gap_projection(native, active, row, frames);
    let missing_native = plan_gap_projection(None, Some((None, 0)), 8, 2);
    let zero_frames = plan_gap_projection(Some(1), Some((None, 0)), 8, 0);
    let idle = plan_gap_projection(Some(1), None, 8, 2);
    let first = plan_gap_projection(Some(1), Some((None, 0)), 8, 2);
    let continued = plan_gap_projection(Some(1), Some((Some(6), 3)), 8, 2);
    let ceiling = plan_gap_projection(Some(1), Some((Some(6), u64::MAX - 1)), 8, 1);
    let overflow = plan_gap_projection(Some(1), Some((None, u64::MAX)), 8, 1);
    let ghost exact = match plan {
        GapProjection::Add { first, lost } => {
            active is Some && lost as int == active->Some_0.1 as int + frames
                && (match active->Some_0.0 { Some(original) => first == original, None => first == row })
        },
        GapProjection::Overflow { first } => active is Some
            && active->Some_0.1 as int + frames > u64::MAX
            && (match active->Some_0.0 { Some(original) => first == original, None => first == row }),
        _ => true,
    };
    assert(exact && missing_native is InvalidSource && zero_frames is InvalidSource && idle is Idle && first == (GapProjection::Add { first: 8, lost: 2 }) && continued == (GapProjection::Add { first: 6, lost: 5 }) && ceiling == (GapProjection::Add { first: 6, lost: u64::MAX }) && overflow == (GapProjection::Overflow { first: 8 })); // checks gap_projection_rule with check_gap_projection in log_projection::indexed_gap_keeps_first_position_and_exact_checked_total
}

pub fn check_metadata_count(entries: usize) {
    let valid = valid_metadata_count(entries);
    let first = valid_metadata_count(1);
    let last = valid_metadata_count(16);
    let absent = valid_metadata_count(0);
    let extra = valid_metadata_count(17);
    assert(valid == (entries > 0 && entries <= 16) && first && last && !absent && !extra); // checks metadata_count_rule with check_metadata_count in log_projection::indexed_metadata_uses_entry_and_scalar_limits
}

pub fn check_metadata_pair(key: &str, value: &str) {
    let valid = valid_metadata_pair(key, value);
    let empty = valid_metadata_pair("", "");
    let text = valid_metadata_pair("key", "value");
    let too_many = valid_metadata_pair("12345678901234567890123456789012345678901234567890123456789012345", "");
    proof {
        reveal_strlit("");
        reveal_strlit("key");
        reveal_strlit("value");
        reveal_strlit("12345678901234567890123456789012345678901234567890123456789012345");
    }
    assert(valid == (key@.len() < 65 && value@.len() < 513) && empty && text && !too_many); // checks metadata_pair_rule with check_metadata_pair in log_projection::indexed_metadata_uses_entry_and_scalar_limits
}

pub fn check_generation_projection(opened: u64, retired: u64, current: u64) {
    let valid = valid_generation_projection(opened, retired, Some(current));
    let empty = valid_generation_projection(0, 0, None);
    let retired_ahead = valid_generation_projection(8, 9, Some(9));
    let tie = valid_generation_projection(9, 9, Some(9));
    let without_open = valid_generation_projection(0, 9, Some(9));
    let past_public_range = valid_generation_projection(1, 9_007_199_254_740_992, Some(9_007_199_254_740_992));
    assert((valid ==> current >= opened && current >= retired && opened > 0 && opened != retired) && empty && retired_ahead && !tie && !without_open && !past_public_range); // checks generation_projection_rule with check_generation_projection in log_projection::native_generation_evidence_requires_the_highest_distinct_generation
}

pub fn check_native_open(active: Option<u64>, prior: u64, next: u64) {
    let valid = valid_native_open_generation(active, Some(prior), next);
    let first = valid_native_open_generation(None, None, 1);
    let zero = valid_native_open_generation(None, None, 0);
    let same = valid_native_open_generation(None, Some(8), 8);
    let active = valid_native_open_generation(Some(2), Some(8), 9);
    assert((valid ==> next > prior) && first && !zero && !same && !active); // checks next_native_open_rule with check_native_open in log_projection::native_generation_evidence_requires_the_highest_distinct_generation
}

pub fn check_native_retirement(active: Option<u64>, current: Option<u64>, prior: u64, next: u64) {
    let actual = plan_native_retirement(active, current, prior, next);
    let absent = plan_native_retirement(Some(4), None, 8, 9);
    let advance = plan_native_retirement(None, Some(8), 8, 9);
    let active = plan_native_retirement(Some(4), Some(8), 8, 9);
    let skipped = plan_native_retirement(None, Some(8), 8, 10);
    let wrong_prior = plan_native_retirement(None, Some(7), 8, 9);
    let ghost correct = match actual {
        NativeRetirement::Advance { generation } =>
            current == Some(prior) && generation == next && prior as int + 1 == next,
        _ => true,
    };
    assert(correct && absent is MissingIdentity && advance == (NativeRetirement::Advance { generation: 9 }) && active is Refused && skipped is Refused && wrong_prior is Refused); // checks native_retirement_rule with check_native_retirement in log_projection::native_retirement_preserves_the_exact_generation_and_refusal
}

pub fn check_observed_position(agent: &str, row_agent: &str, through: u64, sequence: u64) {
    let actual = valid_observed_position(agent, row_agent, through, sequence);
    let greatest = valid_observed_position("agt", "agt", 9_007_199_254_740_990, 9_007_199_254_740_991);
    let beyond = valid_observed_position("agt", "agt", 9_007_199_254_740_991, 9_007_199_254_740_992);
    let foreign = valid_observed_position("agt", "Agt", 0, 1);
    let skipped = valid_observed_position("agt", "agt", 0, 2);
    proof {
        reveal_strlit("agt");
        reveal_strlit("Agt");
    }
    let ghost exact = through as int + 1 == sequence
        && sequence <= 9_007_199_254_740_991u64 && agent@ == row_agent@;
    assert(actual == exact && greatest && !beyond && !foreign && !skipped); // checks observed_position_rule with check_observed_position in log_projection::observed_rows_require_the_original_agent_and_safe_successor
}

pub fn check_observed_source(dated: bool) {
    let selected = valid_observed_source("agt", "agt", 4, 5, dated);
    let wrong_agent = valid_observed_source("agt", "Agt", 4, 5, true);
    let undated = valid_observed_source("agt", "agt", 4, 5, false);
    let wrong_position = valid_observed_source("agt", "agt", 4, 6, true);
    proof {
        reveal_strlit("agt");
        reveal_strlit("Agt");
    }
    assert(selected == dated && !wrong_agent && !undated && !wrong_position); // checks observed_source_rule with check_observed_source in log_projection::observed_rows_require_a_parsed_source_stamp
}

pub fn check_pending_prewrite_source(stamp: &str, dated: bool) {
    let evidence = PrewriteEvidence { operation: 4, source: 7, stamp };
    let valid = valid_pending_prewrite_source(Some(evidence), dated, 7, Some(5));
    let stale = valid_pending_prewrite_source(Some(evidence), true, 8, Some(5));
    let wrong_turn = valid_pending_prewrite_source(Some(evidence), true, 7, Some(6));
    let absent = valid_pending_prewrite_source(None, false, 0, None);
    let undated = valid_pending_prewrite_source(Some(evidence), false, 7, Some(5));
    assert(valid == dated && !stale && !wrong_turn && absent && !undated); // checks pending_prewrite_source_rule with check_pending_prewrite_source in log_projection::pending_failure_checks_the_original_stamp_and_positions
}

pub fn check_failed_turn_prewrite(previous: PrewriteEvidence, turn: u64, source: u64, stamp: &str) {
    let actual = failed_turn_prewrite(Some(previous), turn, source, stamp);
    let retained = PrewriteEvidence { operation: 4, source: 7, stamp: "stamp" };
    let exact = failed_turn_prewrite(Some(retained), 5, 8, "stamp");
    let skipped = failed_turn_prewrite(Some(retained), 5, 9, "stamp");
    let different = failed_turn_prewrite(Some(retained), 5, 8, "other");
    let wrong_turn = failed_turn_prewrite(Some(retained), 6, 8, "stamp");
    let missing = failed_turn_prewrite(None, 5, 8, "stamp");
    proof {
        reveal_strlit("stamp");
        reveal_strlit("other");
    }
    let ghost bound_to_prior = actual is Some ==> actual == Some(previous.source)
        && source as int == previous.source as int + 1 && stamp@ == previous.stamp@;
    assert(bound_to_prior && exact == Some(7) && skipped is None && different is None && wrong_turn is None && missing is None); // checks failed_turn_prewrite_rule with check_failed_turn_prewrite in log_projection::prewrite_failure_is_bound_to_its_turn_head_and_stamp
}

pub fn check_pending_prewrite_position(operation: u64, row: u64, head: u64, turn: Option<u64>) {
    let actual = valid_pending_prewrite_position(operation, row, head, turn);
    let exact = valid_pending_prewrite_position(4, 7, 7, Some(5));
    let stale = valid_pending_prewrite_position(4, 7, 8, Some(5));
    let absent = valid_pending_prewrite_position(u64::MAX, 7, 7, None);
    let wrong = valid_pending_prewrite_position(4, 7, 7, Some(6));
    assert((actual ==> (row == head && turn is Some && turn->Some_0 > operation)) && exact && !stale && !absent && !wrong); // checks pending_prewrite_position_rule with check_pending_prewrite_position in log_projection::prewrite_failure_is_bound_to_its_turn_head_and_stamp
}

pub fn check_projection_head(view: ProjectionHead) {
    let valid = valid_projection_head(view);
    let empty = valid_projection_head(ProjectionHead {
        through: 0, source_head: 0, source_active: None, active: None, completed: None,
        latest: None, title: None, task_status: None, steering: None,
    });
    let source = ProjectionHead {
        through: 9, source_head: 9, source_active: Some(6), active: Some(6), completed: Some(4),
        latest: Some(6), title: Some(4), task_status: Some(9), steering: None,
    };
    let active = valid_projection_head(source);
    let earlier_status = valid_projection_head(ProjectionHead { task_status: Some(5), ..source });
    let unpublished = valid_projection_head(ProjectionHead { steering: Some(9), ..source });
    let wrong_source = valid_projection_head(ProjectionHead { source_head: 8, ..source });
    let ghost points_into_log = valid ==> (view.source_head == view.through
        && view.active == view.source_active && view.steering is None
        && ((view.latest is Some) ==> (view.task_status is Some
            && view.latest->Some_0 <= view.task_status->Some_0 <= view.through)));
    assert(points_into_log && empty && active && !earlier_status && !unpublished && !wrong_source); // checks projection_head_rule with check_projection_head in log_projection::projection_head_certifies_the_selected_turn_and_task_window
}

pub fn check_projection_followups(
    through: u64, active: Option<u64>, commands: Option<u64>, plan: Option<u64>, metadata: Option<u64>,
) {
    let result = valid_projection_followups(through, active, commands, plan, metadata);
    let committed = valid_projection_followups(9, Some(6), Some(1), Some(9), Some(9));
    let at_start = valid_projection_followups(9, Some(6), None, Some(6), None);
    let idle = valid_projection_followups(9, None, None, Some(7), None);
    let future = valid_projection_followups(9, None, None, None, Some(10));
    let ghost exact_plan = result && plan is Some ==> active is Some
        && active->Some_0 < plan->Some_0 && 1 <= plan->Some_0 <= through;
    assert(exact_plan && committed && !at_start && !idle && !future); // checks projection_followups_rule with check_projection_followups in log_projection::projection_followups_require_committed_positions_and_an_active_plan
}

pub fn check_completed_projection(
    turn: u64, terminal: Option<u64>, latest: Option<u64>, active: Option<u64>,
) {
    let result = valid_completed_projection(turn, terminal, latest, active);
    let same_latest = valid_completed_projection(6, Some(9), Some(6), None);
    let before_active = valid_completed_projection(6, Some(9), Some(10), Some(10));
    let same_active = valid_completed_projection(6, Some(9), Some(6), Some(6));
    let no_terminal = valid_completed_projection(6, None, Some(6), None);
    let ghost exact = result ==> terminal is Some && latest is Some && turn <= latest->Some_0
        && (active is Some ==> turn < active->Some_0);
    assert(exact && same_latest && before_active && !same_active && !no_terminal); // checks completed_projection_rule with check_completed_projection in log_projection::completed_projection_requires_terminal_and_earlier_turn
}

pub fn check_native_projection(
    id: Option<&str>, generation: Option<u64>, logged: Option<(&str, u64)>, duplicate: bool,
) {
    let choice = select_native_projection(id, generation, logged, duplicate);
    let same = select_native_projection(Some("native"), Some(3), Some(("native", 3)), true);
    let mismatch = select_native_projection(Some("native"), Some(3), Some(("native", 1)), false);
    let unpublished = select_native_projection(Some("native"), Some(1), None, false);
    let doubled = select_native_projection(Some("native"), Some(1), None, true);
    let incomplete = select_native_projection(Some("native"), None, None, true);
    proof {
        reveal_strlit("native");
        assert('n' == "native"@[0]);
        assert(!'n'.is_whitespace());
    }
    let ghost exact = choice is ValidateUnpublished ==> generation == Some(1)
        && id is Some && logged is None && !duplicate;
    assert(exact && same is Confirmed && mismatch is Mismatch && unpublished is ValidateUnpublished && doubled is Duplicate && incomplete is Confirmed); // checks native_projection_rule with check_native_projection in log_projection::native_projection_preserves_published_identity_and_first_open_refusals
}

pub fn check_response_turn(active: Option<u64>, completed: Option<u64>, latest: Option<u64>) {
    let actual = select_response_turn(active, completed, latest);
    let current = select_response_turn(Some(8), Some(7), Some(8));
    let older_completed = select_response_turn(None, Some(7), Some(7));
    let mismatch = select_response_turn(Some(8), Some(7), Some(7));
    let empty = select_response_turn(None, None, None);
    let ghost no_fallback = active is Some ==> !(actual is Completed);
    let ghost belongs = match actual {
        ResponseTurn::Active => active == latest && latest is Some,
        ResponseTurn::Completed => completed == latest && latest is Some,
        ResponseTurn::None => true,
    };
    assert(no_fallback && belongs && current is Active && older_completed is Completed && mismatch is None && empty is None); // checks response_turn_rule with check_response_turn in log_projection::response_evidence_prefers_the_active_turn_without_fallback
}

pub fn check_response_evidence(sequence: u64, stamp: &str) {
    let approval = plan_response_evidence(8, None, Event::Approval, sequence, stamp, None);
    let completed = plan_response_evidence(8, Some(8), Event::Approval, 9, stamp, None);
    let usage = plan_response_evidence(
        8, Some(8), Event::TurnUsage { turn: Some(8), input: 12, output: 3 }, 9, stamp, None,
    );
    let other_turn = plan_response_evidence(
        8, None, Event::TurnUsage { turn: Some(7), input: 12, output: 3 }, 9, stamp, None,
    );
    let pending = plan_response_evidence(8, None, Event::PrewriteFailure(7), 9, stamp, None);
    let attached = plan_response_evidence(8, None, Event::TurnFailed(8), 10, stamp,
        Some(PrewriteEvidence { operation: 7, source: 9, stamp }));
    let ghost original_pending = match pending {
        Effect::RememberPrewrite(record) =>
            record.operation == 7 && record.source == 9 && record.stamp@ == stamp@,
        _ => false,
    };
    assert(approval == (Effect::Approval { sequence }) && completed is Unchanged && usage == (Effect::Usage { turn: 8, sequence: 9, input: 12, output: 3 }) && other_turn is Unchanged && original_pending && attached == Effect::AttachPrewrite(Some(9))); // checks response_evidence_rule with check_response_evidence in log_projection::response_evidence_keeps_the_original_fields
}

pub fn check_retained_model(model: Option<&str>) {
    let valid = valid_retained_model(model);
    let absent = valid_retained_model(None);
    let empty = valid_retained_model(Some(""));
    let model_name = valid_retained_model(Some("A B"));
    let padded = valid_retained_model(Some(" A"));
    let control = valid_retained_model(Some("A\u{7f}B"));
    proof {
        reveal_strlit("");
        reveal_strlit("A B");
        reveal_strlit(" A");
        reveal_strlit("A\u{7f}B");
        assert("A B"@ =~= seq!['A', ' ', 'B']);
        assert(" A"@ =~= seq![' ', 'A']);
        assert("A\u{7f}B"@ =~= seq!['A', '\u{7f}', 'B']);
        reveal_with_fuel(vstd::utf8::encode_utf8, 5);
        assert(""@.len() == 0);
        assert("A B".spec_bytes().len() == 3);
        assert(!'A'.is_whitespace() && !'B'.is_whitespace() && ' '.is_whitespace());
        assert forall |i: int| 0 <= i < "A B"@.len() implies {
            let scalar = #[trigger] "A B"@[i];
            (scalar as u32) >= 32 && !((scalar as u32) >= 127 && (scalar as u32) < 160)
        } by {
            assert(i == 0 || i == 1 || i == 2);
        }
        assert(" A"@[0] == ' ');
        assert("A\u{7f}B"@[1] == '\u{7f}');
    }
    let ghost bound = valid && model is Some ==> model->Some_0.spec_bytes().len() <= 256;
    assert(bound && absent && empty && model_name && !padded && !control); // checks retained_model_rule with check_retained_model in log_projection::retained_models_keep_optional_text_and_exact_utf8_limit
}

pub fn check_retained_native_id(id: &str) {
    let valid = valid_retained_native_id(id);
    let accepted = valid_retained_native_id(" native ");
    let blank = valid_retained_native_id(" ");
    let empty = valid_retained_native_id("");
    proof {
        reveal_strlit(" native ");
        reveal_strlit(" ");
        reveal_strlit("");
        assert(" native "@ =~= seq![' ', 'n', 'a', 't', 'i', 'v', 'e', ' ']);
        assert(" "@ =~= seq![' ']);
        assert(""@.len() == 0);
        assert(!'n'.is_whitespace() && ' '.is_whitespace());
        reveal_with_fuel(vstd::utf8::encode_utf8, 10);
        assert(" native ".spec_bytes().len() == 8);
    }
    assert((valid ==> id.spec_bytes().len() <= 512 && id@.len() > 0) && accepted && !blank && !empty); // checks retained_native_id_rule with check_retained_native_id in log_projection::retained_native_id_requires_nonblank_text_at_its_utf8_limit
}

pub fn check_steering_successor(fence: Option<(u64, &str)>, sequence: u64, stamp: &str, owner_message: bool) {
    let valid = valid_steering_successor(fence, sequence, stamp, owner_message);
    let current = valid_steering_successor(Some((3, "stamp")), 4, "stamp", true);
    let late = valid_steering_successor(Some((3, "stamp")), 5, "stamp", true);
    let newer = valid_steering_successor(Some((3, "stamp")), 4, "next", true);
    let assistant = valid_steering_successor(Some((3, "stamp")), 4, "stamp", false);
    let no_fence = valid_steering_successor(None, 0, "", false);
    proof {
        reveal_strlit("stamp");
        reveal_strlit("next");
    }
    let ghost fences_owner_row = valid && fence is Some ==> {
        let (prior, original_stamp) = fence->Some_0;
        owner_message && prior as int + 1 == sequence && original_stamp@ == stamp@
    };
    assert(fences_owner_row && current && !late && !newer && !assistant && no_fence); // checks steering_successor_rule with check_steering_successor in log_projection::steering_fence_requires_the_next_same_stamp_owner_message
}

pub fn check_turn_title(
    previous: Option<u64>, turn: u64, first_message: Option<FirstMessageProjection>,
    queued_owner: Option<u64>, had_owner_input: bool,
) {
    let plan = plan_turn_title(previous, turn, first_message, queued_owner, had_owner_input);
    let same_turn = plan_turn_title(None, 7,
        Some(FirstMessageProjection { is_task: false, turn_sequence: Some(7) }), None, false);
    let after_setup = plan_turn_title(None, 8,
        Some(FirstMessageProjection { is_task: false, turn_sequence: Some(7) }), None, true);
    let queued = plan_turn_title(None, 8,
        Some(FirstMessageProjection { is_task: false, turn_sequence: Some(7) }), Some(5), false);
    let task = plan_turn_title(Some(2), 8,
        Some(FirstMessageProjection { is_task: true, turn_sequence: Some(8) }), None, true);
    let ghost keeps_candidate = previous is Some ==> plan.title_turn == previous;
    let ghost queued_not_title = queued_owner is Some ==> !plan.eligible;
    assert(keeps_candidate && queued_not_title && same_turn.title_turn is None && after_setup.title_turn == Some(8) && after_setup.eligible && !queued.eligible && task.title_turn == Some(2) && !task.eligible); // checks turn_title_rule with check_turn_title in log_projection::title_projection_keeps_setup_and_queued_custody
}

pub fn check_publication_head(current: PublicationHead, next: PublicationHead, rows: u64) {
    let ghost intended = next.agent@ == current.agent@
        && next.owner@ == current.owner@
        && next.sandbox@ == current.sandbox@
        && next.workspace@ == current.workspace@
        && next.created_at@ == current.created_at@
        && next.creation_key@ == current.creation_key@
        && next.creation_fingerprint@ == current.creation_fingerprint@
        && next.creation_worktree@ == current.creation_worktree@
        && next.revision >= current.revision
        && rows <= 64 && current.sequence as int + rows as int == next.sequence;
    let valid = valid_publication_head(current, next, rows);
    let original = head("owner", 8, 2);
    let exact_limit = valid_publication_head(original, head("owner", 8, 66), 64);
    let other_owner = valid_publication_head(head("owner", 8, 2), head("Owner", 8, 66), 64);
    let too_many = valid_publication_head(head("owner", 8, 2), head("owner", 8, 67), 65);
    proof {
        reveal_strlit("owner");
        reveal_strlit("Owner");
    }
    assert(valid == intended && exact_limit && !other_owner && !too_many); // checks publication_head_rule with check_publication_head in log_projection::one_source_identity_and_exact_batch_head
}

pub fn check_publication_stamps(stamps: &[&str], index: usize) {
    let valid = valid_publication_stamps(stamps);
    let empty = valid_publication_stamps(&[]);
    let same = valid_publication_stamps(&["stamp", "stamp"]);
    let mixed = valid_publication_stamps(&["stamp", "other"]);
    proof {
        reveal_strlit("stamp");
        reveal_strlit("other");
    }
    let ghost one_stamp = valid && index < stamps@.len()
        ==> stamps@[index as int]@ == stamps@[0]@;
    assert(one_stamp && empty && same && !mixed); // checks publication_stamp_rule with check_publication_stamps in log_projection::publication_requires_one_exact_source_stamp
}

fn head(owner: &str, revision: u64, sequence: u64) -> (head: PublicationHead<'_>)
    ensures
        head.owner@ == owner@, head.revision == revision, head.sequence == sequence,
        head.agent@ == "agt_1"@, head.sandbox@ == "sbx_1"@, head.workspace@ == "wks_1"@,
        head.created_at@ == "stamp"@, head.creation_key@ == "key"@,
        head.creation_fingerprint@ == "fingerprint"@, head.creation_worktree@ == "wkt_1"@,
{
    PublicationHead {
        agent: "agt_1", owner, sandbox: "sbx_1", workspace: "wks_1",
        created_at: "stamp", creation_key: "key", creation_fingerprint: "fingerprint",
        creation_worktree: "wkt_1", revision, sequence,
    }
}

pub fn check_response_fact_positions(evidence: ResponseFactPositions) {
    let actual = valid_response_fact_positions(evidence);
    let matching = ResponseFactPositions {
        turn: 3, through: 8, usage_turn: Some(3), usage: Some(8), approval: Some(5),
        prewrite: Some(5), terminal: Some(6), failed: true,
    };
    let terminal_approval = ResponseFactPositions { approval: Some(6), ..matching };
    let mismatched_usage = ResponseFactPositions { usage_turn: Some(2), ..matching };
    let valid = valid_response_fact_positions(matching);
    let refused_approval = valid_response_fact_positions(terminal_approval);
    let refused_usage = valid_response_fact_positions(mismatched_usage);
    let ghost exact_approval = actual ==> match (evidence.approval, evidence.terminal) {
        (Some(approval), Some(terminal)) => evidence.turn < approval
            && approval <= evidence.through && approval < terminal,
        _ => true,
    };
    assert(exact_approval && valid && !refused_approval && !refused_usage); // checks response_fact_positions_rule with check_response_fact_positions in log_projection::turn_facts_refuse_response_evidence_first
}

pub fn check_turn_fact_positions(facts: TurnFactPositions) {
    let actual = valid_turn_fact_positions(facts);
    let completed = TurnFactPositions {
        turn: 3, through: 8, generation: 2, usage_turn: Some(3), usage: Some(7),
        previous: Some(1), owner: Some(2), first_assistant: Some(5),
        last_message: Some((5, true)), metadata: Some(4), terminal: Some(6),
        first_gap: None, lost_frames: 0, source_completed: true,
        outcome: TurnFactOutcome::Completed,
    };
    let no_owner = TurnFactPositions { owner: None, ..completed };
    let terminal_at_last = TurnFactPositions { terminal: Some(5), ..completed };
    let accepted = valid_turn_fact_positions(completed);
    let refused_owner = valid_turn_fact_positions(no_owner);
    let refused_terminal = valid_turn_fact_positions(terminal_at_last);
    let ghost completed_has_evidence = (actual && facts.outcome is Completed)
        ==> facts.terminal is Some && facts.source_completed && facts.lost_frames == 0;
    assert(completed_has_evidence && accepted && !refused_owner && !refused_terminal); // checks turn_fact_positions_rule with check_turn_fact_positions in log_projection::turn_facts_refuse_response_evidence_first
}

pub fn check_final_turn_answer(completed: bool, lost_frames: u64, sequence: u64) {
    let actual = final_turn_answer(completed, lost_frames, Some((sequence, true, true)));
    let example = final_turn_answer(true, 0, Some((5, true, true)));
    let owner = final_turn_answer(true, 0, Some((5, false, true)));
    let gap = final_turn_answer(true, 1, Some((5, true, true)));
    let ghost exact = actual == (if completed && lost_frames == 0 { Some(sequence) } else { None });
    assert(exact && example == Some(5) && owner == None && gap == None); // checks final_turn_answer_rule with check_final_turn_answer in log_projection::turn_facts_refuse_response_evidence_first
}

pub fn check_turn_fact_validation() {
    let positions = TurnFactPositions {
        turn: 3, through: 8, generation: 2, usage_turn: Some(3), usage: Some(7),
        previous: Some(1), owner: Some(2), first_assistant: Some(5),
        last_message: Some((5, true)), metadata: Some(4), terminal: Some(6),
        first_gap: None, lost_frames: 0, source_completed: true,
        outcome: TurnFactOutcome::Completed,
    };
    let accepted = validate_turn_fact_evidence(TurnFactEvidence {
        positions, response_usage_turn: None, response_usage_sequence: None,
        approval_change_sequence: Some(5), prewrite_failure_sequence: None,
        conversation_id: "c", model: None, start_dated: true,
    });
    let turn_refusal = validate_turn_fact_evidence(TurnFactEvidence {
        positions, response_usage_turn: None, response_usage_sequence: None,
        approval_change_sequence: Some(5), prewrite_failure_sequence: None,
        conversation_id: "c", model: None, start_dated: false,
    });
    let response_refusal = validate_turn_fact_evidence(TurnFactEvidence {
        positions, response_usage_turn: None, response_usage_sequence: None,
        approval_change_sequence: Some(6), prewrite_failure_sequence: None,
        conversation_id: "c", model: None, start_dated: false,
    });
    proof {
        reveal_strlit("c");
        assert("c"@ =~= seq!['c']);
        assert(vstd::utf8::encode_utf8(seq!['c']).len() == 1) by (compute);
        assert("c".spec_bytes().len() == 1);
        assert(!'c'.is_whitespace());
    }
    assert(accepted is Valid && turn_refusal is TurnOutOfInterval && response_refusal is ResponseOutOfInterval); // checks turn_fact_validation_rule with check_turn_fact_validation in log_projection::turn_facts_refuse_response_evidence_first
}

pub fn check_queued_origin_effects(turn: u64) {
    let direct = plan_queued_origin_effects(None, turn);
    let queued = plan_queued_origin_effects(Some(4), turn);
    let ghost consumed = queued is Some && queued->Some_0@[0] == (QueuedOriginEffect::ConsumeReference { sequence: 4, turn });
    let ghost recorded = queued is Some && queued->Some_0@[1] == (QueuedOriginEffect::RecordOwnerMessage { sequence: 4, turn });
    assert(direct is None && consumed && recorded); // checks queued_origin_effects_rule with check_queued_origin_effects in log_projection::a_queued_origin_is_consumed_before_its_message_is_recorded
}

}
