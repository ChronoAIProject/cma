use super::*;

#[test]
fn original_first_command_and_physical_rollback_reach_assess() {
    let mut d = startup_rollback_fixture("agent_start_failure", "failed", "failed");
    d.pass();
    d.inventory(
        "primary",
        M,
        Terminal,
        &[("first_command_settlement", set(&["other", "failed"]))],
    );
    d.reject(Rejection::Contradicted("original_first_command_settled"));
}

fn startup_rollback_fixture(variant: &str, state: &str, disposition: &str) -> Diagnostic {
    let mut d = Diagnostic::new(variant, CaseClass::Fault, "agent", "start");
    d.subject(Child, "worktree", "tree", "start", Some("primary"));
    for (key, value) in [
        ("original_starting_observed", FactValue::Bool(true)),
        ("residual_worktree_count", int(0)),
        ("residual_slot_pid_count", int(0)),
        ("stuck_operation_count", int(0)),
        ("final_state", opaque(state)),
        ("first_command_state", opaque(disposition)),
    ] {
        d.fact(key, value);
    }
    d.inventory(
        "primary",
        M,
        Before,
        &[
            ("agent_state", opaque("starting")),
            ("command_ids", set(&["first"])),
            ("startup_identity", set(&["agent", "tree", "first"])),
        ],
    );
    d.inventory(
        "primary",
        M,
        Settled,
        &[
            ("agent_state", opaque(state)),
            ("command_ids", set(&["first"])),
            ("unfinished_command_ids", set(&[])),
        ],
    );
    d.inventory(
        "primary",
        M,
        Terminal,
        &[
            ("agent_state", opaque(state)),
            ("first_command_settlement", set(&["first", disposition])),
        ],
    );
    for stage in [Terminal, Followup] {
        d.inventory(
            "primary",
            R,
            stage,
            &[
                ("live_pid_count", int(0)),
                ("live_worktree_ids", set(&[])),
                ("startup_quiescence", set(&["agent", "tree"])),
            ],
        );
    }
    if state == "failed" {
        d.retime("primary", R, Terminal, 20_000_000);
        d.inventory_event("physical_quiescence", "primary", R, Terminal);
        d.inventory_event("rollback_commit", "primary", M, Terminal);
        d.inventory_event("rollback_entered", "primary", M, Before);
        d.runner("dispatch", "start", 0);
        d.measure("e2e", "dispatch", "rollback_commit");
    }
    d
}

fn preemption_fixture(parent_retire: bool, dispatch_at: u128) -> Diagnostic {
    let (variant, kind, target) = if parent_retire {
        ("starting_parent_retire", "retire_sandbox", "sandbox")
    } else {
        ("starting_delete", "delete_agent", "agent")
    };
    let mut d = startup_rollback_fixture(variant, "deleted", "interrupted");
    if parent_retire {
        d.subject(AffectedOperation, "parent", target, "preemptor", None);
        d.data.sample.subjects[0].parent_ref = Some(id("parent"));
        d.inventory(
            "parent",
            M,
            Before,
            &[("expected_debt_ids", set(&["debt"]))],
        );
        d.inventory(
            "parent",
            M,
            Settled,
            &[
                ("expected_debt_ids", set(&["debt"])),
                ("settled_debt_ids", set(&["debt"])),
                ("unsettled_debt_ids", set(&[])),
                ("dead_letter_ids", set(&[])),
                ("sandbox_state", opaque("retired")),
            ],
        );
        d.inventory("parent", R, Followup, &[("live_agent_home_ids", set(&[]))]);
    }
    for stage in [Before, Terminal] {
        d.inventory(
            "primary",
            M,
            stage,
            &[("preemptor_identity", set(&[kind, target, "preemptor"]))],
        );
    }
    d.retime("primary", M, Before, 499_999_998);
    d.retime("primary", R, Terminal, 1_000_000_000);
    d.retime("primary", M, Terminal, 3_499_800_000);
    d.retime("primary", M, Settled, 3_500_000_000);
    d.retime("primary", R, Followup, 3_600_000_000);
    d.inventory_event("preemptor_admitted", "primary", M, Before);
    d.inventory_event("physical_quiescence", "primary", R, Terminal);
    d.inventory_event("terminal", "primary", M, Terminal);
    d.runner("start_dispatch", "start", 0);
    d.runner("preemptor_dispatch", "preemptor", dispatch_at);
    d.event_fact(
        "preemptor_dispatch_identity",
        "preemptor_dispatch",
        set(&[kind, target, "preemptor"]),
    );
    d.measure("starting_overlap", "start_dispatch", "preemptor_admitted");
    d.measure("delete_to_deleted", "preemptor_dispatch", "terminal");
    d
}

#[test]
fn startup_preemption_cap_starts_at_the_actual_preemptor_dispatch() {
    for parent_retire in [false, true] {
        preemption_fixture(parent_retire, 499_900_000).pass();
        let mut delayed = preemption_fixture(parent_retire, 499_500_000);
        let admitted = &delayed.data.sample.events["preemptor_admitted"].at;
        let terminal = &delayed.data.sample.events["terminal"].at;
        assert!(
            sample_latency(admitted, terminal, &delayed.clocks)
                .unwrap()
                .upper_ns
                < 3_000_000_000
        );
        delayed.reject(Rejection::Contradicted("delete_to_deleted"));
        delayed.runner("preemptor_dispatch", "other-operation", 499_900_000);
        delayed.measure("delete_to_deleted", "preemptor_dispatch", "terminal");
        delayed.reject(Rejection::Contradicted("preemptor_dispatch"));
        let mut wrong_target = preemption_fixture(parent_retire, 499_900_000);
        let kind = if parent_retire {
            "retire_sandbox"
        } else {
            "delete_agent"
        };
        wrong_target.event_fact(
            "preemptor_dispatch_identity",
            "preemptor_dispatch",
            set(&[kind, "other-resource", "preemptor"]),
        );
        wrong_target.reject(Rejection::Contradicted("preemptor_dispatch_identity"));
    }
}

#[test]
fn interrupted_turn_uses_the_authoritative_old_turn_cutoff() {
    let mut d = Diagnostic::new(
        "turn_mid_tool_interrupt",
        CaseClass::Fault,
        "old-turn",
        "cancel",
    );
    for (key, value) in [
        ("command_effect_count", int(1)),
        ("interrupted_event_count", int(1)),
        ("tool_pid_count_after", int(0)),
        ("post_cutoff_tokens", int(0)),
        ("agent_state_after", opaque("ready")),
        ("target_turn_ref", opaque("old-turn")),
        ("same_session", FactValue::Bool(true)),
        ("next_response_ok", FactValue::Bool(true)),
        ("tool_active_before", FactValue::Bool(true)),
    ] {
        d.fact(key, value);
    }
    d.inventory(
        "primary",
        M,
        Before,
        &[
            (
                "turn_identity",
                set(&["original-command", "old-turn", "session"]),
            ),
            ("command_ids", set(&["original-command"])),
        ],
    );
    d.inventory(
        "primary",
        M,
        Terminal,
        &[
            (
                "cancelled_turn_identity",
                set(&["original-command", "old-turn", "session", "cancel"]),
            ),
            ("agent_state", opaque("ready")),
            ("interrupted_event_count", int(1)),
            ("log_seq_head", int(12)),
        ],
    );
    let interrupt = witness(Source::MongoMajority, "mongo", "old-turn", 30_000_000);
    d.record("primary", M, Terminal)
        .facts
        .get_mut("cancelled_turn_identity")
        .unwrap()
        .witness = interrupt.clone();
    d.subject_event("turn_interrupted", "primary", interrupt);
    d.inventory_event("agent_ready", "primary", M, Terminal);
    d.inventory("primary", M, Settled, &[("agent_state", opaque("ready"))]);
    d.inventory(
        "primary",
        M,
        Followup,
        &[
            ("post_cutoff_tokens", int(0)),
            ("old_turn_cutoff_identity", set(&["old-turn", "cancel"])),
            ("cutoff_log_seq", int(12)),
            (
                "next_turn_identity",
                set(&["next-command", "next-turn", "session"]),
            ),
            ("command_ids", set(&["original-command", "next-command"])),
            ("next_turn_state", opaque("completed")),
        ],
    );
    d.inventory(
        "primary",
        R,
        Before,
        &[
            ("session_ids", set(&["session"])),
            ("tool_pid_count", int(1)),
            ("active_tool_turn_ref", opaque("old-turn")),
        ],
    );
    d.inventory("primary", R, Settled, &[("tool_pid_count", int(0))]);
    d.inventory(
        "primary",
        R,
        Followup,
        &[
            ("tool_pid_count", int(0)),
            ("session_ids", set(&["session"])),
        ],
    );
    d.inventory_event("next_turn_completed", "primary", M, Followup);
    d.runner("interrupt_dispatch", "cancel", 10_000_000);
    d.measure("interrupt", "interrupt_dispatch", "agent_ready");
    d.pass();
    d.inventory("primary", M, Followup, &[("post_cutoff_tokens", int(1))]);
    d.reject(Rejection::Contradicted("old_turn_output_cutoff"));
}
