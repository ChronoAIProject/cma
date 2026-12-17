use crate::alv2::types::{CaseClass, CaseSpec, FaultKind, Row};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Mark {
    Dispatch,
    WorkspaceReady,
    WorkspaceRemoved,
    AgentReady,
    DurableAdmitted,
    InterruptDispatch,
    TurnInterruptedAndReady,
    AgentStoppedAndQuiescent,
    AgentDeleted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Latency {
    pub(crate) start: Mark,
    pub(crate) end: Mark,
    pub(crate) p50_ms: Option<u64>,
    pub(crate) p95_ms: Option<u64>,
    pub(crate) cap_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Rule {
    pub(crate) spec: CaseSpec,
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "read only by the population assessment tests")
    )]
    pub(crate) minimum_trials: u16,
    pub(crate) latency: Option<Latency>,
    pub(crate) scenario_offset_ms: Option<u64>,
}

const fn spec(
    row: Row,
    variant: &'static str,
    class: CaseClass,
    expected_fault_kinds: &'static [FaultKind],
) -> CaseSpec {
    CaseSpec {
        row,
        variant,
        population: variant,
        class,
        expected_fault_kinds,
    }
}

const fn sla(
    row: Row,
    variant: &'static str,
    start: Mark,
    end: Mark,
    p50_ms: Option<u64>,
    p95_ms: Option<u64>,
    cap_ms: Option<u64>,
) -> Rule {
    Rule {
        spec: spec(row, variant, CaseClass::Sla, &[]),
        minimum_trials: 100,
        latency: Some(Latency {
            start,
            end,
            p50_ms,
            p95_ms,
            cap_ms,
        }),
        scenario_offset_ms: None,
    }
}

const fn fault(
    row: Row,
    variant: &'static str,
    receipt: &'static [FaultKind],
    scenario_offset_ms: Option<u64>,
) -> Rule {
    Rule {
        spec: spec(row, variant, CaseClass::Fault, receipt),
        minimum_trials: 3,
        latency: None,
        scenario_offset_ms,
    }
}

const fn replay(row: Row, variant: &'static str) -> Rule {
    Rule {
        spec: spec(
            row,
            variant,
            CaseClass::Conformance,
            &[FaultKind::RuntimeAuthorityConformance],
        ),
        minimum_trials: 3,
        latency: None,
        scenario_offset_ms: None,
    }
}

const fn realism(row: Row, variant: &'static str) -> Rule {
    Rule {
        spec: spec(row, variant, CaseClass::Realism, &[]),
        minimum_trials: 1,
        latency: None,
        scenario_offset_ms: None,
    }
}

pub(crate) fn cases() -> Vec<CaseSpec> {
    rules().iter().map(|rule| rule.spec).collect()
}

pub(crate) fn rules() -> &'static [Rule] {
    use FaultKind::*;
    use Mark::*;
    use Row::*;

    const RULES: &[Rule] = &[
        sla(
            Row812,
            "workspace_create_empty",
            Dispatch,
            WorkspaceReady,
            None,
            Some(2_000),
            Some(180_000),
        ),
        sla(
            Row812,
            "workspace_create_small_repo",
            Dispatch,
            WorkspaceReady,
            None,
            None,
            Some(180_000),
        ),
        sla(
            Row812,
            "workspace_delete_active",
            Dispatch,
            WorkspaceRemoved,
            None,
            Some(1_500),
            None,
        ),
        sla(
            Row812,
            "workspace_delete_paused",
            Dispatch,
            WorkspaceRemoved,
            None,
            Some(80),
            None,
        ),
        fault(
            Row812,
            "workspace_setup_failure",
            &[FixtureSetupFailure],
            None,
        ),
        fault(Row812, "workspace_offline_removal", &[OtherApproved], None),
        fault(
            Row812,
            "workspace_namesake_active",
            &[OtherApproved],
            Some(10),
        ),
        fault(
            Row812,
            "workspace_namesake_paused",
            &[OtherApproved],
            Some(10),
        ),
        replay(Row812, "operation_replay_workspace_create"),
        replay(Row812, "operation_replay_workspace_delete_active"),
        replay(Row812, "operation_replay_workspace_delete_paused"),
        realism(Row812, "workspace_create_empty"),
        sla(
            Row813,
            "agent_start",
            Dispatch,
            AgentReady,
            Some(1_200),
            Some(3_000),
            Some(60_000),
        ),
        fault(Row813, "agent_start_failure", &[AgentStartFailure], None),
        fault(Row813, "starting_delete", &[LifecycleContention], Some(500)),
        fault(
            Row813,
            "starting_parent_retire",
            &[LifecycleContention],
            Some(500),
        ),
        fault(Row813, "agent_start_timeout", &[AgentStartFailure], None),
        replay(Row813, "operation_replay_agent_create"),
        realism(Row813, "agent_start"),
        sla(
            Row814,
            "turn_admit",
            Dispatch,
            DurableAdmitted,
            None,
            Some(40),
            None,
        ),
        sla(
            Row814,
            "turn_interrupt",
            InterruptDispatch,
            TurnInterruptedAndReady,
            None,
            Some(1_500),
            Some(5_000),
        ),
        fault(
            Row814,
            "turn_mid_tool_interrupt",
            &[ControlledAgentActivity],
            None,
        ),
        fault(Row814, "turn_revive_timeout", &[SchedulingPending], None),
        replay(Row814, "operation_replay_turn_admit"),
        replay(Row814, "operation_replay_turn_interrupt"),
        realism(Row814, "turn_admit"),
        sla(
            Row815,
            "agent_stop",
            Dispatch,
            AgentStoppedAndQuiescent,
            None,
            Some(2_000),
            None,
        ),
        sla(
            Row815,
            "agent_restart",
            Dispatch,
            AgentReady,
            None,
            Some(3_500),
            Some(45_000),
        ),
        sla(
            Row815,
            "agent_delete",
            Dispatch,
            AgentDeleted,
            None,
            Some(2_000),
            None,
        ),
        fault(
            Row815,
            "stop_background_activity",
            &[ControlledAgentActivity],
            None,
        ),
        fault(
            Row815,
            "stop_first_100ms",
            &[LifecycleContention],
            Some(100),
        ),
        fault(
            Row815,
            "stop_first_200ms",
            &[LifecycleContention],
            Some(200),
        ),
        fault(Row815, "restart_timeout", &[OtherApproved], None),
        fault(Row815, "delete_bound_agent", &[OtherApproved], None),
        fault(Row815, "delete_agent_paused", &[OtherApproved], None),
        replay(Row815, "operation_replay_agent_stop"),
        replay(Row815, "operation_replay_agent_restart"),
        replay(Row815, "operation_replay_agent_delete"),
        replay(Row815, "operation_replay_agent_delete_paused"),
        realism(Row815, "agent_restart"),
    ];
    RULES
}
