//! The independent creation populations and their observation requirements.

use super::super::types::{CaseClass, CaseSpec, FaultKind, Row};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreationVariant {
    WarmStandard,
    WarmDesktop,
    ColdStandard,
    DesktopReadiness,
    IssuanceFailure,
    WarmAmLoss,
    InstallFailure,
    RuntimeStartFailure,
    TenFailuresThenSuccess,
    ReplayWarmCreate,
    ReplayColdCreate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LatencyBounds {
    pub p50_ns: u64,
    pub p95_ns: u64,
    pub cap_ns: u64,
}

const SECOND: u64 = 1_000_000_000;
const WARM: LatencyBounds = LatencyBounds {
    p50_ns: 1_800_000_000,
    p95_ns: 4 * SECOND,
    cap_ns: 30 * SECOND,
};
const COLD: LatencyBounds = LatencyBounds {
    p50_ns: 15 * SECOND,
    p95_ns: 35 * SECOND,
    cap_ns: 120 * SECOND,
};

impl CreationVariant {
    pub const ALL: [Self; 11] = [
        Self::WarmStandard,
        Self::WarmDesktop,
        Self::ColdStandard,
        Self::DesktopReadiness,
        Self::IssuanceFailure,
        Self::WarmAmLoss,
        Self::InstallFailure,
        Self::RuntimeStartFailure,
        Self::TenFailuresThenSuccess,
        Self::ReplayWarmCreate,
        Self::ReplayColdCreate,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::WarmStandard => "warm_standard",
            Self::WarmDesktop => "warm_desktop",
            Self::ColdStandard => "cold_standard",
            Self::DesktopReadiness => "desktop_readiness",
            Self::IssuanceFailure => "issuance_failure",
            Self::WarmAmLoss => "warm_am_loss",
            Self::InstallFailure => "install_failure",
            Self::RuntimeStartFailure => "runtime_start_failure",
            Self::TenFailuresThenSuccess => "ten_failures_then_success",
            Self::ReplayWarmCreate => "operation_replay_warm_create",
            Self::ReplayColdCreate => "operation_replay_cold_create",
        }
    }

    pub const fn warm(self) -> bool {
        matches!(
            self,
            Self::WarmStandard
                | Self::WarmDesktop
                | Self::DesktopReadiness
                | Self::IssuanceFailure
                | Self::WarmAmLoss
                | Self::ReplayWarmCreate
        )
    }

    pub const fn row(self) -> Row {
        if self.warm() {
            Row::Row811A
        } else {
            Row::Row811B
        }
    }

    pub fn parse(variant: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.label() == variant)
    }

    pub const fn bounds(self) -> Option<LatencyBounds> {
        match self {
            Self::WarmStandard | Self::WarmDesktop => Some(WARM),
            Self::ColdStandard => Some(COLD),
            _ => None,
        }
    }

    pub const fn required_trials(self) -> usize {
        if self.bounds().is_some() {
            100
        } else {
            3
        }
    }

    pub const fn fault_kinds(self) -> &'static [FaultKind] {
        match self {
            Self::DesktopReadiness => &[FaultKind::ControlledAgentActivity],
            Self::IssuanceFailure => &[FaultKind::CredentialIssuanceFailure],
            Self::WarmAmLoss => &[FaultKind::AmAbruptLoss],
            Self::InstallFailure | Self::TenFailuresThenSuccess => {
                &[FaultKind::FixtureSetupFailure]
            }
            Self::RuntimeStartFailure => &[FaultKind::RuntimeStartExit],
            _ => &[],
        }
    }

    pub const fn replay(self) -> bool {
        matches!(self, Self::ReplayWarmCreate | Self::ReplayColdCreate)
    }

    pub const fn class(self) -> CaseClass {
        if self.replay() {
            CaseClass::Conformance
        } else if self.bounds().is_some() {
            CaseClass::Sla
        } else {
            CaseClass::Fault
        }
    }

    pub const fn spec(self, class: CaseClass) -> CaseSpec {
        CaseSpec {
            row: self.row(),
            variant: self.label(),
            population: self.label(),
            class,
            expected_fault_kinds: self.fault_kinds(),
        }
    }

    pub const fn desktop(self) -> bool {
        matches!(self, Self::WarmDesktop | Self::DesktopReadiness)
    }

    pub const fn attempt_count(self) -> usize {
        match self {
            Self::TenFailuresThenSuccess => 11,
            _ => 1,
        }
    }

    pub const fn hard_observation_ns(self) -> u64 {
        if self.warm() {
            WARM.cap_ns
        } else {
            COLD.cap_ns
        }
    }
}

pub const WARM_FACTS: &[&str] = &[
    "warm_bundle_count",
    "new_logical_create_count",
    "first_prompt_count",
    "desktop_probe_stalls_30s",
    "final_state",
    "slot_delta",
    "extra_key_count",
    "orphan_pod_count",
    "orphan_pvc_count",
    "original_operation_preserved",
];

pub const COLD_FACTS: &[&str] = &[
    "used_warm_pool",
    "install_exit_code",
    "consecutive_crashes",
    "final_state",
    "slot_delta",
    "extra_key_count",
    "quota_refused_http_409_count",
    "failed_create_count",
    "success_create_count",
    "orphans_count",
];

pub const WARM_READY_EVENTS: &[&str] = &[
    "durable_admitted",
    "first_prompt_started",
    "agent_ready",
    "listener_ready",
];

pub const FAILURE_EVENTS: &[&str] = &["failed_commit", "slot_release_commit", "external_settled"];
