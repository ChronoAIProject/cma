use cma_core_store::operation_rules::restart_ready_rules::*;

#[test]
fn restart_ready_orders_writes_and_refusals() {
    let mut facts = ReadyFacts::<u8, u8, u8> {
        fence: None,
        running: None,
        prepared: None,
        matched: None,
        history: None,
        effect_fenced: false,
        lineage_fenced: false,
        settled: None,
        event_written: false,
    };
    assert_eq!(ready_step(&facts), ReadyStep::CheckFence);
    facts.fence = Some(ReadyFence::Stale);
    assert_eq!(ready_step(&facts), ReadyStep::Stale);
    facts.fence = Some(ReadyFence::Superseded);
    assert_eq!(ready_step(&facts), ReadyStep::Superseded);
    facts.fence = Some(ReadyFence::Current);
    assert_eq!(ready_step(&facts), ReadyStep::ReadRunning);
    facts.running = Some(None);
    assert_eq!(ready_step(&facts), ReadyStep::Superseded);
    facts.running = Some(Some(&1));
    assert_eq!(ready_step(&facts), ReadyStep::Prepare(&1));
    facts.prepared = Some(&2);
    assert_eq!(ready_step(&facts), ReadyStep::MatchRow(&2));
    facts.matched = Some(false);
    assert_eq!(ready_step(&facts), ReadyStep::Superseded);
    facts.matched = Some(true);
    assert_eq!(ready_step(&facts), ReadyStep::Record(&2));
    facts.history = Some(None);
    assert_eq!(ready_step(&facts), ReadyStep::SequenceConflict);
    facts.history = Some(Some(&3));
    assert_eq!(ready_step(&facts), ReadyStep::FenceEffect);
    facts.effect_fenced = true;
    assert_eq!(ready_step(&facts), ReadyStep::FenceLineage);
    facts.lineage_fenced = true;
    assert_eq!(ready_step(&facts), ReadyStep::Settle(&2));
    facts.settled = Some(ReadyFence::Stale);
    assert_eq!(ready_step(&facts), ReadyStep::Stale);
    facts.settled = Some(ReadyFence::Superseded);
    assert_eq!(ready_step(&facts), ReadyStep::Superseded);
    facts.settled = Some(ReadyFence::Current);
    assert_eq!(ready_step(&facts), ReadyStep::AppendEvent);
    facts.event_written = true;
    assert_eq!(ready_step(&facts), ReadyStep::Published(&2, &3));
}

#[test]
fn restart_checks_source_before_lease() {
    let lease = ReadyLease {
        renewed: true,
        held: 11,
        fence: 11,
        updated: Some(7),
        published: Some(7),
    };
    assert_eq!(running_step(true, true, true, None), RunningStep::ReadLease);
    assert_eq!(
        running_step(true, true, true, Some(lease)),
        RunningStep::Running
    );
    for bad in [
        ReadyLease {
            renewed: false,
            ..lease
        },
        ReadyLease { held: 12, ..lease },
        ReadyLease {
            updated: None,
            ..lease
        },
        ReadyLease {
            published: None,
            ..lease
        },
        ReadyLease {
            published: Some(6),
            ..lease
        },
    ] {
        assert_eq!(
            running_step(true, true, true, Some(bad)),
            RunningStep::Conflict
        );
        for (source, idle, continues) in [
            (false, true, true),
            (true, false, true),
            (true, true, false),
        ] {
            assert_eq!(
                running_step(source, idle, continues, Some(bad)),
                RunningStep::Superseded
            );
        }
    }
}

#[test]
fn restart_ready_logs_follow_a_successful_transition() {
    assert_eq!(ready_plan(false, u64::MAX, 3, 5), ReadyPlan::Conflict);
    assert_eq!(
        ready_plan(true, u64::MAX - 1, 3, 5),
        ReadyPlan::SequenceConflict
    );
    assert_eq!(
        ready_plan(true, u64::MAX - 2, 3, 5),
        ReadyPlan::Publish {
            opened: u64::MAX - 1,
            ready: u64::MAX,
            incarnation: 3,
            fence: 5,
            clear_debt: true,
        }
    );
}

#[test]
fn restart_ready_readback_needs_exact_history() {
    let witness = ReadyWitness {
        agent: "agent",
        operation: &1,
        finality: &2,
        attachment: &3,
        dispatch: &4,
    };
    assert_eq!(
        ready_readback(witness, None, false),
        ReadyReadback::Read {
            agent: "agent",
            status: "ready",
            operation: &1,
            finality: &2,
            attachment: &3,
            dispatch: &4,
        }
    );
    assert_eq!(
        ready_readback(witness, Some(false), true),
        ReadyReadback::Unconfirmed
    );
    assert_eq!(
        ready_readback(witness, Some(true), false),
        ReadyReadback::VerifyHistory
    );
    assert_eq!(
        ready_readback(witness, Some(true), true),
        ReadyReadback::Applied
    );
}

#[test]
fn restart_ready_requires_exact_live_hierarchy() {
    let good = ReadyHierarchy {
        renewed_agent: true,
        stop_requested: false,
        active_turn: false,
        worktree: 5,
        source_worktree: 5,
        sandbox_active: true,
        retained_runtime: true,
        workspace_ready: true,
        worktree_ready: true,
        provenance: ("sandbox", 4, "boot", "home"),
        runtime: ("sandbox", 4, "boot", "home"),
        reopened: "conversation",
        source_conversation: "conversation",
        current_conversation: Some("conversation"),
        resume: Some("conversation"),
        pinned: true,
    };
    assert!(ready_hierarchy(good));
    assert!(!ready_hierarchy(ReadyHierarchy {
        stop_requested: true,
        ..good
    }));
    assert!(!ready_hierarchy(ReadyHierarchy {
        pinned: false,
        ..good
    }));
    assert!(!ready_hierarchy(ReadyHierarchy {
        runtime: ("sandbox", 4, "changed", "home"),
        ..good
    }));
    assert!(!ready_hierarchy(ReadyHierarchy {
        resume: None,
        ..good
    }));
}

#[test]
fn restart_ready_readback_needs_operation_time() {
    assert_eq!(ready_snapshot(None::<u64>), ReadySnapshot::Unconfirmed);
    assert_eq!(ready_snapshot(Some(17u64)), ReadySnapshot::ReadAt(17));
}

#[test]
fn restart_ready_requires_its_acknowledged_sealed_dispatch() {
    let authority = ReadyAuthority {
        restart: true,
        executing: true,
        writer: 9,
        original: 7,
        agent: "agent",
        workspace: "workspace",
        operation: "restart",
        effect: "reopen",
    };
    let runtime = ("sandbox", 3, "boot", "home");
    let receipt = ReadyReceipt {
        writer: 9,
        original: 7,
        workspace: Some("workspace"),
        agent: "agent",
        effect: "reopen",
        runtime,
    };
    let dispatch = ReadyDispatch {
        operation: "restart",
        writer: 9,
        original: 7,
        workspace: Some("workspace"),
        runtime,
        effect: "reopen",
        attachment_effect: "reopen",
        attachment_sealed: true,
    };
    assert!(ready_receipt(authority, receipt, dispatch));
    assert!(!ready_receipt(
        authority,
        ReadyReceipt {
            writer: 8,
            ..receipt
        },
        dispatch
    ));
    assert!(!ready_receipt(
        authority,
        receipt,
        ReadyDispatch {
            attachment_sealed: false,
            ..dispatch
        }
    ));
    assert!(!ready_receipt(
        authority,
        receipt,
        ReadyDispatch {
            workspace: None,
            ..dispatch
        }
    ));
    assert!(!ready_receipt(
        authority,
        receipt,
        ReadyDispatch {
            runtime: ("sandbox", 3, "other", "home"),
            ..dispatch
        }
    ));
}

#[test]
fn restart_ready_captures_its_transaction_agent() {
    let observed = 17u64;
    assert!(std::ptr::eq(
        ready_capture_source(RunningStep::Running, &observed).unwrap(),
        &observed
    ));
    for stage in [RunningStep::ReadLease, RunningStep::Superseded, RunningStep::Conflict] {
        assert_eq!(ready_capture_source(stage, &observed), None);
    }
}
