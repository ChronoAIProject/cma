use cma_types::{SandboxId, SubjectId};
use cma_usage::{
    billing_payload::freeze,
    sandbox_usage::{Allocation, UsageEvent, UsageEventKind, UsageTotals},
};
use serde_json::json;

const API_URL: &str = "https://billing.example/api/v1/";
const PLAN: &str = "fixture-plan";
const UTC_DAY: u64 = 86_400;

fn event(start: u64, end: u64, allocation: Allocation) -> UsageEvent {
    let quantity = allocation.usage(end - start).unwrap();
    UsageEvent {
        sandbox_id: SandboxId("sandbox-fixture".into()),
        owner: SubjectId("owner-fixture".into()),
        revision: 2,
        source_seq: 4,
        kind: UsageEventKind::Checkpoint,
        started_at: start,
        ended_at: end,
        quantity,
        next_allocation: allocation.clone(),
        allocation,
        status: "active".into(),
    }
}

#[test]
fn billing_payload_preserves_midnight_ids_and_the_last_second() {
    let usage = event(
        UTC_DAY - 10,
        UTC_DAY + 10,
        Allocation {
            running: true,
            cpu_millis: 1_500,
            memory_mib: 0,
            disk_gib: 10,
        },
    );
    let batch = freeze(&usage, API_URL, PLAN).unwrap();
    assert_eq!(batch.version, 1);
    assert_eq!(batch.api_url, API_URL);
    assert_eq!(batch.plan_code, PLAN);
    assert_eq!(batch.owner, "owner-fixture");
    assert_eq!(batch.external_subscription_id, "owner-fixture:fixture-plan");
    assert_eq!(batch.events.len(), 4);
    assert_eq!(
        batch.events[0],
        json!({
            "transaction_id":"cma-usage:sandbox-fixture:2:86390:cma_sandbox_cpu_millis_seconds",
            "external_subscription_id":"owner-fixture:fixture-plan",
            "code":"cma_sandbox_cpu_millis_seconds",
            "timestamp":86399,
            "properties":{
                "quantity":"15000","sandbox_id":"sandbox-fixture","service_code":"cma-sandbox",
                "interval_started_at":86390,"interval_ended_at":86400
            }
        })
    );
    assert_eq!(batch.events[1]["code"], "cma_sandbox_disk_gib_seconds");
    assert_eq!(batch.events[1]["properties"]["quantity"], "100");
    assert_eq!(batch.events[2]["code"], "cma_sandbox_cpu_millis_seconds");
    assert_eq!(batch.events[2]["timestamp"], 86_409);
    assert_eq!(batch.events[3]["code"], "cma_sandbox_disk_gib_seconds");
}

#[test]
fn billing_payload_preserves_the_first_interval_refusal() {
    let mut usage = event(
        10,
        20,
        Allocation {
            running: true,
            cpu_millis: 2,
            memory_mib: 3,
            disk_gib: 4,
        },
    );
    usage.quantity = UsageTotals::default();
    assert_eq!(
        freeze(&usage, API_URL, PLAN).unwrap_err(),
        "usage_quantity_mismatch"
    );
    usage.ended_at = 9;
    assert_eq!(
        freeze(&usage, API_URL, PLAN).unwrap_err(),
        "invalid_usage_interval"
    );
    usage.started_at = 0;
    usage.ended_at = u64::MAX;
    assert_eq!(freeze(&usage, API_URL, PLAN).unwrap_err(), "usage_overflow");
}

#[test]
fn billing_payload_keeps_its_exact_provider_event_limit() {
    for days in [1_000, 1_001] {
        let usage = event(
            0,
            days * UTC_DAY,
            Allocation {
                disk_gib: 1,
                ..Allocation::default()
            },
        );
        let result = freeze(&usage, API_URL, PLAN);
        if days == 1_000 {
            let batch = result.unwrap();
            assert_eq!(batch.events.len(), 1_000);
            assert_eq!(batch.events[999]["timestamp"], 86_399_999);
        } else {
            assert_eq!(
                result.unwrap_err(),
                "usage_interval_requires_manual_backfill"
            );
        }
    }
}
