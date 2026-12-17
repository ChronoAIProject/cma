//! Frozen Table 8.1 hard caps must equal the candidate's admitted lease budgets.

use super::catalog;
use crate::alv2::sandbox::{definitions, Operation};
use cma_qualification::lease_contract::budget;

fn deadline_ns(operation: &str) -> u128 {
    budget(operation)
        .unwrap_or_else(|| panic!("{operation} is not an admitted operation"))
        .hard_deadline
        .as_nanos()
}

#[test]
fn table_8_1_hard_caps_equal_the_admitted_lease_budgets() {
    for (row, variant, key, operation) in [
        ("8.1-1A", "warm_standard", "e2e", "claim_prepared_sandbox"),
        ("8.1-1A", "warm_desktop", "e2e", "claim_prepared_sandbox"),
        ("8.1-1B", "cold_standard", "e2e", "provision_sandbox"),
        ("8.1-2", "workspace_create_empty", "e2e", "create_workspace"),
        (
            "8.1-2",
            "workspace_create_small_repo",
            "e2e",
            "create_workspace",
        ),
        ("8.1-3", "agent_start", "e2e", "start_agent"),
        ("8.1-4", "turn_interrupt", "e2e", "turn"),
        ("8.1-5", "agent_restart", "e2e", "restart_agent"),
        ("8.1-6", "pause_manual", "e2e", "pause_sandbox"),
        ("8.1-6", "pause_idle", "e2e", "pause_sandbox"),
        ("8.1-7", "revive_manual", "e2e", "revive_sandbox"),
        ("8.1-7", "revive_message", "e2e", "revive_sandbox"),
        ("8.1-8", "update_active", "e2e", "update_sandbox_image"),
        ("8.1-8", "update_paused", "revive_leg", "revive_sandbox"),
        (
            "8.1-8",
            "update_paused",
            "update_leg",
            "update_sandbox_image",
        ),
    ] {
        let cap = catalog::row(row)
            .and_then(|row| row.variants.iter().find(|entry| entry.name == variant))
            .and_then(|entry| entry.measurements.iter().find(|entry| entry.key == key))
            .and_then(|measurement| measurement.max_ns)
            .unwrap_or_else(|| panic!("{row} {variant} {key} has no hard cap"));
        assert_eq!(
            u128::from(cap),
            deadline_ns(operation),
            "{row} {variant} {key}"
        );
    }
}

#[test]
fn sandbox_transition_caps_equal_the_admitted_lease_budgets() {
    let mut compared = 0;
    for case in definitions() {
        for metric in case.metrics {
            let operation = match (case.operation, metric.key) {
                (Operation::ManualPause | Operation::IdlePause, _) => "pause_sandbox",
                (Operation::ManualRevive | Operation::MessageRevive, _)
                | (Operation::PausedUpdate, "revive_leg") => "revive_sandbox",
                (Operation::ActiveUpdate, _) | (Operation::PausedUpdate, "update_leg") => {
                    "update_sandbox_image"
                }
                // Retirement has P95 targets only; its attempt budget is not a table cap.
                _ => {
                    assert_eq!(metric.cap, None, "{} {}", case.variant, metric.key);
                    continue;
                }
            };
            let cap = metric
                .cap
                .unwrap_or_else(|| panic!("{} {} has no cap", case.variant, metric.key));
            assert_eq!(
                cap.as_nanos(),
                deadline_ns(operation),
                "{} {}",
                case.variant,
                metric.key
            );
            compared += 1;
        }
    }
    assert_eq!(compared, 7);
}
