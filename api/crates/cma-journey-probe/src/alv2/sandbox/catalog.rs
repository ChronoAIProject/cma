use super::super::types::{CaseClass, CaseSpec, FaultKind, Row};
use super::REVIVE_LIMIT_MS;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    ManualPause,
    IdlePause,
    ManualRevive,
    MessageRevive,
    ActiveUpdate,
    PausedUpdate,
    Retire,
    EraseAccount,
    ObserveOutbox,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Metric {
    pub key: &'static str,
    pub p50: Option<Duration>,
    pub p95: Duration,
    pub cap: Option<Duration>,
}

const fn metric(key: &'static str, p50_ms: u64, p95_ms: u64, cap_ms: u64) -> Metric {
    Metric {
        key,
        p50: Some(Duration::from_millis(p50_ms)),
        p95: Duration::from_millis(p95_ms),
        cap: Some(Duration::from_millis(cap_ms)),
    }
}

const PAUSE: &[Metric] = &[metric("e2e", 1_500, 4_000, 30_000)];
const REVIVE: &[Metric] = &[metric("e2e", 4_000, 10_000, REVIVE_LIMIT_MS)];
const UPDATE: &[Metric] = &[metric("e2e", 12_000, 30_000, 120_000)];
const PAUSED_UPDATE: &[Metric] = &[
    metric("revive_leg", 4_000, 10_000, REVIVE_LIMIT_MS),
    metric("update_leg", 12_000, 30_000, 120_000),
];
const RETIRE: &[Metric] = &[
    Metric {
        key: "api",
        p50: None,
        p95: Duration::from_millis(50),
        cap: None,
    },
    Metric {
        key: "full",
        p50: None,
        p95: Duration::from_secs(25),
        cap: None,
    },
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Case {
    pub row: Row,
    pub variant: &'static str,
    pub operation: Operation,
    pub class: CaseClass,
    pub minimum: usize,
    pub metrics: &'static [Metric],
    pub expected_fault_kinds: &'static [FaultKind],
}

impl Case {
    const fn sla(
        row: Row,
        variant: &'static str,
        operation: Operation,
        metrics: &'static [Metric],
    ) -> Self {
        Self {
            row,
            variant,
            operation,
            class: CaseClass::Sla,
            minimum: 100,
            metrics,
            expected_fault_kinds: &[],
        }
    }

    const fn fault(
        row: Row,
        variant: &'static str,
        operation: Operation,
        expected_fault_kinds: &'static [FaultKind],
    ) -> Self {
        Self {
            row,
            variant,
            operation,
            class: CaseClass::Fault,
            minimum: 3,
            metrics: &[],
            expected_fault_kinds,
        }
    }

    const fn replay(row: Row, variant: &'static str, operation: Operation) -> Self {
        Self {
            row,
            variant,
            operation,
            class: CaseClass::Conformance,
            minimum: 3,
            metrics: &[],
            expected_fault_kinds: &[],
        }
    }

    const fn realism(row: Row, variant: &'static str, operation: Operation) -> Self {
        Self {
            row,
            variant,
            operation,
            class: CaseClass::Realism,
            minimum: 1,
            metrics: &[],
            expected_fault_kinds: &[],
        }
    }
}

const PAUSE_ROW: Row = Row::Row816;
const REVIVE_ROW: Row = Row::Row817;
const UPDATE_ROW: Row = Row::Row818;
const RETIRE_ROW: Row = Row::Row819;

pub fn cases() -> Vec<CaseSpec> {
    definitions()
        .iter()
        .map(|case| CaseSpec {
            row: case.row,
            variant: case.variant,
            population: case.variant,
            class: case.class,
            expected_fault_kinds: case.expected_fault_kinds,
        })
        .collect()
}

pub fn definitions() -> &'static [Case] {
    use FaultKind::*;
    use Operation::*;

    const DEFINITIONS: &[Case] = &[
        Case::sla(PAUSE_ROW, "pause_manual", ManualPause, PAUSE),
        Case::sla(PAUSE_ROW, "pause_idle", IdlePause, PAUSE),
        Case::fault(
            PAUSE_ROW,
            "pause_three_active",
            ManualPause,
            &[ControlledAgentActivity],
        ),
        Case::fault(PAUSE_ROW, "pause_three_idle", IdlePause, &[OtherApproved]),
        Case::replay(PAUSE_ROW, "operation_replay_pause_manual", ManualPause),
        Case::replay(PAUSE_ROW, "operation_replay_pause_idle", IdlePause),
        Case::realism(PAUSE_ROW, "pause_manual", ManualPause),
        Case::sla(REVIVE_ROW, "revive_manual", ManualRevive, REVIVE),
        Case::sla(REVIVE_ROW, "revive_message", MessageRevive, REVIVE),
        Case::fault(
            REVIVE_ROW,
            "revive_original_after_release",
            ManualRevive,
            &[OtherApproved],
        ),
        Case::fault(
            REVIVE_ROW,
            "revive_one_session_invalid",
            ManualRevive,
            &[SavedSessionInvalid],
        ),
        Case::fault(
            REVIVE_ROW,
            "revive_pending_timeout",
            ManualRevive,
            &[SchedulingPending],
        ),
        Case::fault(
            REVIVE_ROW,
            "revive_message_timeout",
            MessageRevive,
            &[SchedulingPending],
        ),
        Case::replay(REVIVE_ROW, "operation_replay_revive_manual", ManualRevive),
        Case::replay(REVIVE_ROW, "operation_replay_revive_message", MessageRevive),
        Case::realism(REVIVE_ROW, "revive_manual", ManualRevive),
        Case::sla(UPDATE_ROW, "update_active", ActiveUpdate, UPDATE),
        Case::sla(UPDATE_ROW, "update_paused", PausedUpdate, PAUSED_UPDATE),
        Case::fault(
            UPDATE_ROW,
            "update_bad_start",
            ActiveUpdate,
            &[RuntimeBadTarget],
        ),
        Case::fault(
            UPDATE_ROW,
            "update_bad_handshake",
            ActiveUpdate,
            &[RuntimeBadTarget],
        ),
        Case::fault(
            UPDATE_ROW,
            "update_paused_bad_target",
            PausedUpdate,
            &[RuntimeBadTarget],
        ),
        Case::fault(
            UPDATE_ROW,
            "update_paused_first_timeout",
            PausedUpdate,
            &[SchedulingPending],
        ),
        Case::fault(
            UPDATE_ROW,
            "update_old_image_timeout",
            ActiveUpdate,
            &[OtherApproved],
        ),
        Case::replay(UPDATE_ROW, "operation_replay_update_active", ActiveUpdate),
        Case::replay(UPDATE_ROW, "operation_replay_update_paused", PausedUpdate),
        Case::realism(UPDATE_ROW, "update_active", ActiveUpdate),
        Case::sla(RETIRE_ROW, "retire_active", Retire, RETIRE),
        Case::fault(RETIRE_ROW, "retire_provisioning", Retire, &[OtherApproved]),
        Case::fault(RETIRE_ROW, "retire_paused", Retire, &[OtherApproved]),
        Case::fault(RETIRE_ROW, "retire_rotating", Retire, &[OtherApproved]),
        Case::fault(
            RETIRE_ROW,
            "retire_unavailable",
            Retire,
            &[RuntimeUnavailable],
        ),
        Case::fault(RETIRE_ROW, "retire_reviving", Retire, &[OtherApproved]),
        Case::fault(RETIRE_ROW, "retire_failed", Retire, &[OtherApproved]),
        Case::fault(
            RETIRE_ROW,
            "retire_immediate_recreate",
            Retire,
            &[OtherApproved],
        ),
        Case::fault(
            RETIRE_ROW,
            "retire_bound_sandbox",
            Retire,
            &[ProviderFinalityObservation],
        ),
        Case::fault(
            RETIRE_ROW,
            "account_erasure",
            EraseAccount,
            &[ProviderFinalityObservation],
        ),
        Case::fault(
            RETIRE_ROW,
            "outbox_alert",
            ObserveOutbox,
            &[OutboxAlertObservation],
        ),
        Case::replay(RETIRE_ROW, "operation_replay_retire", Retire),
        Case::replay(RETIRE_ROW, "operation_replay_account_erasure", EraseAccount),
        Case::realism(RETIRE_ROW, "retire_active", Retire),
    ];
    DEFINITIONS
}
