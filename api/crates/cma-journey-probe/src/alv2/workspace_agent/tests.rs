use super::predicates::*;
use std::collections::BTreeSet;

#[test]
fn workspace_reconcile_distinguishes_old_and_new_lineage() {
    let mut evidence = WorkspaceRecreation {
        old_ref: Some("old"),
        new_ref: Some("new"),
        removed_ref: Some("old"),
        cleanup_ref: Some("old"),
        retained_ref: Some("new"),
        marker_before: Some("marker-hash"),
        marker_after: Some("marker-hash"),
        recreated_after_ns: Some(10_000_000),
        approved_tolerance_ns: Some(500_000),
        old_directory_present: Some(false),
        new_directory_present: Some(true),
        stuck_removing: Some(0),
    };
    assert_eq!(workspace_recreation(&evidence), Ok(()));
    evidence.cleanup_ref = Some("new");
    assert_eq!(
        workspace_recreation(&evidence),
        Err(Rejection::Contradicted("cleanup_targets_old_lineage"))
    );
    evidence.cleanup_ref = Some("old");
    evidence.recreated_after_ns = Some(100_000_000);
    evidence.approved_tolerance_ns = Some(90_000_000);
    assert_eq!(
        workspace_recreation(&evidence),
        Err(Rejection::Contradicted("recreate_gap"))
    );
}

#[test]
fn offline_remove_requires_actual_no_runtime_observation() {
    let mut evidence = OfflineRemoval {
        removed_ref: Some("old"),
        tombstone_ref: Some("old"),
        consumed_ref: Some("old"),
        actual_runtime_calls: Some(0),
        actual_revives: Some(0),
        terminal_removed: Some(true),
        old_directory_after_revive: Some(false),
    };
    assert_eq!(offline_removal(&evidence), Ok(()));
    evidence.actual_runtime_calls = None;
    assert_eq!(
        offline_removal(&evidence),
        Err(Rejection::Missing("offline_runtime_rpc_count"))
    );
    evidence.actual_runtime_calls = Some(1);
    assert_eq!(
        offline_removal(&evidence),
        Err(Rejection::Contradicted("offline_runtime_rpc_count"))
    );
}

#[test]
fn starting_agent_rollback_requires_process_and_command_evidence() {
    let mut evidence = StartRollback {
        agent_ref: Some("agent"),
        starting_agent_ref: Some("agent"),
        first_command_ref: Some("command"),
        settled_command_ref: Some("command"),
        first_command_disposition: Some(FirstCommandTerminal::Interrupted),
        terminal: Some(StartTerminal::Deleted),
        physical_before_commit: Some(true),
        residual_slot_pids: Some(0),
        residual_worktrees: Some(0),
        stuck_operations: Some(0),
        delete_to_terminal_ns: Some(3_000_000_000),
    };
    assert_eq!(start_rollback(&evidence, StartTerminal::Deleted), Ok(()));
    evidence.residual_slot_pids = None;
    assert_eq!(
        start_rollback(&evidence, StartTerminal::Deleted),
        Err(Rejection::Missing("residual_slot_pid_count"))
    );
    evidence.residual_slot_pids = Some(0);
    evidence.settled_command_ref = Some("other-command");
    assert_eq!(
        start_rollback(&evidence, StartTerminal::Deleted),
        Err(Rejection::Contradicted("original_first_command_settled"))
    );
    evidence.settled_command_ref = Some("command");
    evidence.terminal = Some(StartTerminal::Failed);
    evidence.first_command_disposition = Some(FirstCommandTerminal::Failed);
    assert_eq!(start_rollback(&evidence, StartTerminal::Failed), Ok(()));
}

#[test]
fn turn_admission_and_interrupt_measure_separate_terminals() {
    let mut timeline = TurnTimeline {
        dispatch: Some(1_000_000_000),
        durable_admitted: Some(1_040_000_001),
        interrupt_dispatch: Some(2_000_000_000),
        turn_interrupted: Some(2_900_000_000),
        agent_ready: Some(7_000_000_000),
    };
    let mut evidence = TurnInterruption {
        target_turn: Some("old-turn"),
        interrupted_turn: Some("old-turn"),
        original_session: Some("session"),
        next_session: Some("session"),
        next_turn: Some("new-turn"),
        next_response_ok: Some(true),
        tool_active: Some(true),
        remaining_tool_pids: Some(0),
        interrupted_events: Some(1),
        post_cutoff_tokens: Some(0),
    };
    assert_eq!(timeline.admission_ns(), Ok(40_000_001));
    assert_eq!(timeline.interrupt_ns(), Ok(5_000_000_000));
    assert_eq!(turn_interruption(&evidence, &timeline), Ok(()));
    timeline.agent_ready = Some(7_000_000_001);
    assert_eq!(
        turn_interruption(&evidence, &timeline),
        Err(Rejection::Contradicted("turn_interrupt_cap"))
    );
    timeline.agent_ready = Some(7_000_000_000);
    evidence.post_cutoff_tokens = Some(1);
    assert_eq!(
        turn_interruption(&evidence, &timeline),
        Err(Rejection::Contradicted("post_cutoff_tokens"))
    );
    timeline.turn_interrupted = None;
    assert_eq!(
        timeline.interrupt_ns(),
        Err(Rejection::Missing("turn_interrupted"))
    );
    assert_eq!(timeline.admission_ns(), Ok(40_000_001));
}

fn ids(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|id| (*id).into()).collect()
}

#[test]
fn agent_stop_restart_requires_same_context_and_settlement() {
    let commands = ids(&["first", "second"]);
    let empty = ids(&[]);
    let mut evidence = StopRestart {
        home_before: Some("home"),
        home_after: Some("home"),
        context_before: Some("context"),
        context_after: Some("context"),
        first_command_ref: Some("first"),
        unfinished_before: Some(&commands),
        interrupted_in_stop: Some(&commands),
        unfinished_after: Some(&empty),
        post_stop_pids: Some(0),
        writer_size_before: Some(32),
        writer_size_after: Some(32),
        marker_before: Some("marker"),
        marker_after: Some("marker"),
        restart_conflicts: Some(0),
    };
    assert_eq!(stop_restart(&evidence), Ok(()));
    evidence.post_stop_pids = Some(1);
    assert_eq!(
        stop_restart(&evidence),
        Err(Rejection::Contradicted("post_stop_pid_count"))
    );
    evidence.post_stop_pids = Some(0);
    evidence.writer_size_after = Some(33);
    assert_eq!(
        stop_restart(&evidence),
        Err(Rejection::Contradicted("writer_stays_quiescent"))
    );
    evidence.writer_size_after = Some(32);
    let partial = ids(&["second"]);
    evidence.interrupted_in_stop = Some(&partial);
    assert_eq!(
        stop_restart(&evidence),
        Err(Rejection::Contradicted("atomic_command_settlement"))
    );
    evidence.interrupted_in_stop = Some(&commands);
    evidence.context_after = Some("foreign");
    assert_eq!(
        stop_restart(&evidence),
        Err(Rejection::Contradicted("restart_retains_home_and_context"))
    );
}

#[test]
fn gateway_unbind_compares_actual_target_identity() {
    use super::row_checks::gateway_binding_additions;
    use crate::alv2::types::{FactItem, Id};

    let before = ids(&["old", "control"]);
    let after = ids(&["control"]);
    let connections = ids(&["shared-connection"]);
    let empty = ids(&[]);
    let next = ids(&["control", "replacement"]);
    let mut evidence = GatewayUnbind {
        target_binding: Some("old"),
        ingress_binding: Some("old"),
        active_before: Some(&before),
        active_after: Some(&after),
        connections_before: Some(&connections),
        connections_after: Some(&connections),
        permitted_replacement: None,
        elapsed_ns: Some(5_000_000_000),
        failures_503: Some(0),
    };
    assert_eq!(gateway_unbind(&evidence), Ok(()));
    evidence.active_after = Some(&before);
    assert_eq!(
        gateway_unbind(&evidence),
        Err(Rejection::Contradicted("old_binding_inactive"))
    );
    evidence.active_after = Some(&empty);
    assert_eq!(
        gateway_unbind(&evidence),
        Err(Rejection::Contradicted("only_target_binding_changed"))
    );
    evidence.active_after = Some(&next);
    assert_eq!(
        gateway_unbind(&evidence),
        Err(Rejection::Contradicted("only_target_binding_changed"))
    );
    evidence.permitted_replacement = Some("replacement");
    assert_eq!(gateway_unbind(&evidence), Ok(()));
    evidence.ingress_binding = Some("other");
    assert_eq!(
        gateway_unbind(&evidence),
        Err(Rejection::Contradicted("actual_signed_ingress_on_target"))
    );

    let binding = |id| FactItem::Id(Id::new(id).unwrap());
    let control = binding("control");
    let old = binding("old");
    let replacement = binding("replacement");
    let before = [old, control.clone()];
    assert_eq!(
        gateway_binding_additions(
            &before,
            &[control.clone(), replacement.clone()],
            Some(&replacement),
        ),
        Ok(())
    );
    assert_eq!(
        gateway_binding_additions(
            &before,
            &[control, binding("unrelated")],
            Some(&replacement)
        ),
        Err(Rejection::Contradicted("unexpected_gateway_binding"))
    );
}

#[test]
fn validator_vectors_keep_exact_percentiles_and_independent_caps() {
    use super::assess_population;

    for (variant, lower, bound, upper) in [
        ("turn_admit", 20_000_000, 40_000_000, 41_000_000),
        (
            "workspace_delete_paused",
            50_000_000,
            80_000_000,
            90_000_000,
        ),
    ] {
        let mut observations = [lower; 100];
        observations[94] = bound;
        observations[95..].fill(upper);
        let valid = assess_population(variant, &observations).unwrap();
        assert_eq!(
            (valid.p50_ns, valid.p95_ns, valid.max_ns),
            (lower, bound, upper)
        );
        observations[94] += 1;
        assert_eq!(
            assess_population(variant, &observations),
            Err(Rejection::Contradicted("p95"))
        );
        assert_eq!(
            assess_population(variant, &observations[..99]),
            Err(Rejection::Missing("sla_population"))
        );
    }

    let mut interruption = [1_500_000_000; 100];
    interruption[99] = 5_000_000_000;
    assert_eq!(
        assess_population("turn_interrupt", &interruption)
            .unwrap()
            .max_ns,
        5_000_000_000
    );
    interruption[99] += 1;
    assert_eq!(
        assess_population("turn_interrupt", &interruption),
        Err(Rejection::Contradicted("operation_cap"))
    );
}

#[test]
fn each_workspace_and_agent_replay_requires_independent_trials() {
    use super::assess_replays;
    use crate::alv2::types::Row;
    use std::path::Path;

    for (row, expected_variants) in [
        (Row::Row812, 3),
        (Row::Row813, 1),
        (Row::Row814, 2),
        (Row::Row815, 4),
    ] {
        let checks = assess_replays(Path::new("."), &[], &[], row);
        assert_eq!(checks.len(), expected_variants);
        for check in checks {
            assert!(check.variant.starts_with("operation_replay_"));
            assert!(check.sample_ids.is_empty());
            assert_eq!(
                check.verdict,
                Err(Rejection::Missing("operation_replay_trials"))
            );
        }
    }
}

pub(crate) mod authority_cases;
