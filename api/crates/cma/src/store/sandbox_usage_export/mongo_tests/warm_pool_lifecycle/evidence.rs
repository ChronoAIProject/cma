use super::*;
use layer2_core::sandbox::store::PageRequest;
use layer2_core::sandbox_usage::{UsageEvent, UsageTotals};

pub(super) async fn assert_chain(fixture: &Fixture, parent: &Sandbox) -> Vec<UsageEvent> {
    let usage = fixture.store.usage(&parent.id).await.unwrap().unwrap();
    assert_eq!(usage.source_revision, parent.revision);
    assert!(usage.complete_lifecycle);
    let ledger = fixture
        .store
        .usage_events(&parent.id, &PageRequest::default())
        .await
        .unwrap()
        .items;
    assert_eq!(u64::try_from(ledger.len()).unwrap(), usage.revision);
    assert_eq!(ledger[0].kind, UsageEventKind::Created);
    for (index, event) in ledger.iter().enumerate() {
        assert_eq!(event.revision, u64::try_from(index + 1).unwrap());
        assert_ne!(event.kind, UsageEventKind::Baseline);
        let row = fixture
            .db
            .collection::<Document>(CAPTURES)
            .find_one(doc! {"_id": event.transaction_id()})
            .await
            .unwrap()
            .unwrap();
        let captured = super::super::super::project::read_capture(&row).unwrap();
        assert_eq!(captured.source, *event);
        assert!(!captured.source_gap);
        if index == 0 {
            assert_eq!(captured.previous_revision, None);
        } else {
            let previous = &ledger[index - 1];
            assert_eq!(Some(previous.revision), captured.previous_revision);
            assert_eq!(previous.ended_at, event.started_at);
            assert!(
                event.source_seq == previous.source_seq
                    || event.source_seq == previous.source_seq + 1
            );
        }
    }
    let sources = fixture
        .store
        .sandbox_events(&parent.id, 0, 200)
        .await
        .unwrap();
    assert_eq!(usage.source_seq, sources.last().unwrap().seq);
    assert!(matches!(sources[0].kind, SandboxEventKind::Created));
    for source in sources {
        assert!(
            ledger.iter().any(|event| event.source_seq == source.seq),
            "missing usage observation for Sandbox event {}",
            source.seq
        );
    }
    ledger
}

pub(super) async fn project(fixture: &Fixture, parent: &Sandbox, ledger: &[UsageEvent]) {
    let capture = fixture.capture();
    for row in ledger {
        assert!(capture
            .project_one(&source_id(parent, row.revision), now())
            .await
            .unwrap());
    }
}

pub(super) fn quantities(compute: u64, disk: u64) -> UsageTotals {
    UsageTotals {
        uptime_seconds: compute,
        cpu_millis_seconds: compute * 1000,
        memory_mib_seconds: compute * 500,
        disk_gib_seconds: disk,
    }
}

pub(super) fn wire_quantities(events: &[Value], at: &str) -> UsageTotals {
    let minute_ms = (timestamp(at).unwrap() * 1000).to_string();
    let facts = events
        .iter()
        .flat_map(|event| event["facts"].as_array().unwrap())
        .filter(|fact| fact["bucket_start_ms"] == minute_ms);
    let mut totals = UsageTotals::default();
    for fact in facts {
        let quantity = |name: &str| {
            fact["quantities"][name]
                .as_str()
                .unwrap()
                .parse::<u64>()
                .unwrap()
        };
        totals.uptime_seconds += fact["audit_time"]["compute_uptime_ms"]
            .as_str()
            .unwrap()
            .parse::<u64>()
            .unwrap()
            / 1000;
        totals.cpu_millis_seconds += quantity("sandbox_cpu_millis_seconds");
        totals.memory_mib_seconds += quantity("sandbox_memory_mib_seconds");
        totals.disk_gib_seconds += quantity("sandbox_disk_gib_seconds");
    }
    totals
}
