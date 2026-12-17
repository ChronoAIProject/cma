use super::{fault, sla, strict_maximum, timing, variant, Class, Row, Variant};
use crate::alv2::sandbox::REVIVE_LIMIT_MS;

pub(super) const WARM_CREATE: Row = Row {
    id: "8.1-1A",
    variants: &[
        sla(
            "warm_standard",
            &[timing("e2e", Some(1_800), Some(4_000), Some(30_000))],
        ),
        sla(
            "warm_desktop",
            &[timing("e2e", Some(1_800), Some(4_000), Some(30_000))],
        ),
        fault("desktop_readiness", &["controlled_agent_activity"]),
        fault("issuance_failure", &["credential_issuance_failure"]),
        fault("warm_am_loss", &["am_abrupt_loss"]),
    ],
    replay_operations: &["warm_create"],
};

pub(super) const COLD_CREATE: Row = Row {
    id: "8.1-1B",
    variants: &[
        sla(
            "cold_standard",
            &[timing("e2e", Some(15_000), Some(35_000), Some(120_000))],
        ),
        fault("install_failure", &["fixture_setup_failure"]),
        fault("runtime_start_failure", &["runtime_start_exit"]),
        fault("ten_failures_then_success", &["fixture_setup_failure"]),
    ],
    replay_operations: &["cold_create"],
};

pub(super) const WORKSPACE: Row = Row {
    id: "8.1-2",
    variants: &[
        sla(
            "workspace_create_empty",
            &[timing("e2e", None, Some(2_000), Some(180_000))],
        ),
        sla(
            "workspace_create_small_repo",
            &[timing("e2e", None, None, Some(180_000))],
        ),
        sla(
            "workspace_delete_active",
            &[timing("e2e", None, Some(1_500), None)],
        ),
        sla(
            "workspace_delete_paused",
            &[timing("e2e", None, Some(80), None)],
        ),
        fault("workspace_setup_failure", &["fixture_setup_failure"]),
        fault("workspace_offline_removal", &["other_approved"]),
        fault("workspace_namesake_active", &[]),
        fault("workspace_namesake_paused", &[]),
    ],
    replay_operations: &[
        "workspace_create",
        "workspace_delete_active",
        "workspace_delete_paused",
    ],
};

pub(super) const AGENT_START: Row = Row {
    id: "8.1-3",
    variants: &[
        sla(
            "agent_start",
            &[timing("e2e", Some(1_200), Some(3_000), Some(60_000))],
        ),
        fault("agent_start_failure", &["agent_start_failure"]),
        fault("starting_delete", &["lifecycle_contention"]),
        fault("starting_parent_retire", &["lifecycle_contention"]),
        fault("agent_start_timeout", &["agent_start_failure"]),
    ],
    replay_operations: &["agent_create"],
};

pub(super) const TURN: Row = Row {
    id: "8.1-4",
    variants: &[
        sla("turn_admit", &[timing("e2e", None, Some(40), None)]),
        sla(
            "turn_interrupt",
            &[timing("e2e", None, Some(1_500), Some(5_000))],
        ),
        fault("turn_mid_tool_interrupt", &["controlled_agent_activity"]),
        fault("turn_revive_timeout", &["scheduling_pending"]),
    ],
    replay_operations: &["turn_admit", "turn_interrupt"],
};

pub(super) const AGENT_LIFECYCLE: Row = Row {
    id: "8.1-5",
    variants: &[
        sla("agent_stop", &[timing("e2e", None, Some(2_000), None)]),
        sla(
            "agent_restart",
            &[timing("e2e", None, Some(3_500), Some(45_000))],
        ),
        sla("agent_delete", &[timing("e2e", None, Some(2_000), None)]),
        fault("stop_background_activity", &["controlled_agent_activity"]),
        fault("stop_first_100ms", &["lifecycle_contention"]),
        fault("stop_first_200ms", &["lifecycle_contention"]),
        fault("restart_timeout", &["other_approved"]),
        fault("delete_bound_agent", &["other_approved"]),
        fault("delete_agent_paused", &["other_approved"]),
    ],
    replay_operations: &[
        "agent_stop",
        "agent_restart",
        "agent_delete",
        "agent_delete_paused",
    ],
};

pub(super) const PAUSE: Row = Row {
    id: "8.1-6",
    variants: &[
        sla(
            "pause_manual",
            &[timing("e2e", Some(1_500), Some(4_000), Some(30_000))],
        ),
        sla(
            "pause_idle",
            &[timing("e2e", Some(1_500), Some(4_000), Some(30_000))],
        ),
        fault("pause_three_active", &["controlled_agent_activity"]),
        fault("pause_three_idle", &[]),
    ],
    replay_operations: &["pause_manual", "pause_idle"],
};

pub(super) const REVIVE: Row = Row {
    id: "8.1-7",
    variants: &[
        sla(
            "revive_manual",
            &[timing(
                "e2e",
                Some(4_000),
                Some(10_000),
                Some(REVIVE_LIMIT_MS),
            )],
        ),
        sla(
            "revive_message",
            &[timing(
                "e2e",
                Some(4_000),
                Some(10_000),
                Some(REVIVE_LIMIT_MS),
            )],
        ),
        fault("revive_original_after_release", &["other_approved"]),
        fault("revive_one_session_invalid", &["saved_session_invalid"]),
        fault("revive_pending_timeout", &["scheduling_pending"]),
        fault("revive_message_timeout", &["scheduling_pending"]),
    ],
    replay_operations: &["revive_manual", "revive_message"],
};

pub(super) const UPDATE: Row = Row {
    id: "8.1-8",
    variants: &[
        sla(
            "update_active",
            &[timing("e2e", Some(12_000), Some(30_000), Some(120_000))],
        ),
        sla(
            "update_paused",
            &[
                timing(
                    "revive_leg",
                    Some(4_000),
                    Some(10_000),
                    Some(REVIVE_LIMIT_MS),
                ),
                timing("update_leg", Some(12_000), Some(30_000), Some(120_000)),
                timing("e2e", None, None, None),
            ],
        ),
        fault("update_bad_start", &["runtime_bad_target"]),
        fault("update_bad_handshake", &["runtime_bad_target"]),
        fault("update_paused_bad_target", &["runtime_bad_target"]),
        fault("update_paused_first_timeout", &["scheduling_pending"]),
        fault("update_old_image_timeout", &["other_approved"]),
    ],
    replay_operations: &["update_active", "update_paused"],
};

const RETIRE_FAULT_TIMING: &[super::Measurement] = &[
    strict_maximum("api", 50),
    timing("full", None, None, Some(25_000)),
];

const fn retire_fault(name: &'static str, fault_kinds: &'static [&'static str]) -> Variant {
    variant(
        name,
        Class::FaultOrConformance,
        RETIRE_FAULT_TIMING,
        fault_kinds,
    )
}

pub(super) const RETIRE: Row = Row {
    id: "8.1-9",
    variants: &[
        sla(
            "retire_active",
            &[
                timing("api", None, Some(50), None),
                timing("full", None, Some(25_000), None),
            ],
        ),
        retire_fault("retire_provisioning", &[]),
        retire_fault("retire_paused", &[]),
        retire_fault("retire_rotating", &[]),
        retire_fault("retire_unavailable", &["runtime_unavailable"]),
        retire_fault("retire_reviving", &[]),
        retire_fault("retire_failed", &[]),
        retire_fault("retire_immediate_recreate", &[]),
        retire_fault("retire_bound_sandbox", &[]),
        fault("account_erasure", &["provider_finality_observation"]),
        fault("outbox_alert", &["outbox_alert_observation"]),
    ],
    replay_operations: &["retire", "account_erasure"],
};
