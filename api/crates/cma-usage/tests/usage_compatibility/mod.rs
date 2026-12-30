use cma_usage::{
    budget::{
        BudgetError, ClosureReason, CloudObservation, CloudSpendPolicy, PlatformBudgetPolicy,
        PlatformPeriodLedger, SpendLevels,
    },
    sandbox_metrics::{Range, ReportInput},
    sandbox_usage::{UsageError, UsageEvent, UsageTotals},
    sandbox_usage_evidence::project,
};
use serde_json::json;

pub(super) fn event() -> UsageEvent {
    serde_json::from_value(json!({
        "sandbox_id": "sbx_metered",
        "owner": "owner-metered",
        "revision": 9,
        "source_seq": 12,
        "kind": "paused",
        "started_at": 59,
        "ended_at": 121,
        "allocation": {"running": true, "cpu_millis": 250, "memory_mib": 512, "disk_gib": 8},
        "next_allocation": {"running": false, "cpu_millis": 0, "memory_mib": 0, "disk_gib": 8},
        "status": "paused",
        "quantity": {
            "uptime_seconds": 62, "cpu_millis_seconds": 15_500,
            "memory_mib_seconds": 31_744, "disk_gib_seconds": 496
        }
    }))
    .unwrap()
}

#[test]
fn billed_interval_preserves_quantity_and_stored_shape() {
    let event = event();
    assert_eq!(event.transaction_id(), "cma-usage:sbx_metered:9");
    assert_eq!(
        event.within(60, 120),
        Ok(UsageTotals {
            uptime_seconds: 60,
            cpu_millis_seconds: 15_000,
            memory_mib_seconds: 30_720,
            disk_gib_seconds: 480,
        })
    );
    assert_eq!(event.within(121, 200), Ok(UsageTotals::default()));
    assert_eq!(event.within(120, 60), Err(UsageError::InvalidTime));
    assert_eq!(
        serde_json::to_value(&event).unwrap()["quantity"],
        json!({"uptime_seconds": 62, "cpu_millis_seconds": 15500,
               "memory_mib_seconds": 31744, "disk_gib_seconds": 496})
    );
    assert_eq!(
        event.allocation.usage(u64::MAX / 512 + 1),
        Err(UsageError::Overflow)
    );
    assert_eq!(
        UsageTotals {
            uptime_seconds: 1,
            cpu_millis_seconds: 2,
            memory_mib_seconds: 4,
            disk_gib_seconds: 8,
        }
        .checked_add(&UsageTotals {
            uptime_seconds: 10,
            cpu_millis_seconds: 20,
            memory_mib_seconds: 40,
            disk_gib_seconds: 80,
        }),
        Ok(UsageTotals {
            uptime_seconds: 11,
            cpu_millis_seconds: 22,
            memory_mib_seconds: 44,
            disk_gib_seconds: 88,
        }),
    );
    assert_eq!(
        UsageTotals {
            disk_gib_seconds: u64::MAX,
            ..UsageTotals::default()
        }
        .checked_add(&event.quantity),
        Err(UsageError::Overflow)
    );
}

#[test]
fn minute_evidence_preserves_partial_buckets_and_cursor_limit() {
    let mut event = event();
    let first = project(&event, 59).unwrap();
    let quantities: Vec<_> = first
        .facts
        .iter()
        .map(|fact| {
            (
                fact.part,
                fact.bucket_start,
                fact.quantity.cpu_millis_seconds,
            )
        })
        .collect();
    assert_eq!(quantities, [(0, 0, 250), (1, 60, 15_000), (2, 120, 250)]);
    assert_eq!((first.next_second, first.complete), (121, true));
    assert_eq!(project(&event, 61), Err(UsageError::InvalidTime));
    event.ended_at = 3_841;
    event.quantity = UsageTotals {
        uptime_seconds: 3_782,
        cpu_millis_seconds: 945_500,
        memory_mib_seconds: 1_936_384,
        disk_gib_seconds: 30_256,
    };
    let page = project(&event, 59).unwrap();
    assert_eq!(
        (page.facts.len(), page.next_second, page.complete),
        (64, 3_840, false)
    );
    let last = project(&event, 3_840).unwrap();
    assert_eq!(
        (last.facts.len(), last.next_second, last.complete),
        (1, 3_841, true)
    );
    assert_eq!(last.facts[0].retained_home_seconds, 1);
}

#[test]
fn reports_bound_half_open_ranges_and_unaligned_chart_points() {
    assert_eq!(Range { from: 10, to: 3 }.seconds(), 0);
    assert_eq!(
        Range { from: 10, to: 20 }.intersect(Range { from: 20, to: 30 }),
        Range { from: 20, to: 20 },
    );
    assert_eq!(Range { from: 1, to: 4 }.seconds(), 3);
    assert_eq!(
        Range { from: 10, to: 20 }.intersect(Range { from: 13, to: 22 }),
        Range { from: 13, to: 20 },
    );
    let input = ReportInput {
        from: Some(1),
        to: Some(604_801),
        ..ReportInput::default()
    };
    assert_eq!(input.validate(604_801).unwrap().step_seconds, 600);
    assert_eq!(
        ReportInput {
            from: Some(1),
            to: Some(2_592_001),
            ..ReportInput::default()
        }
        .validate(2_592_001)
        .unwrap()
        .step_seconds,
        3_600
    );
    let error = ReportInput {
        from: Some(1),
        to: Some(2_592_002),
        step_seconds: Some(1),
        ..ReportInput::default()
    }
    .validate(2_592_002)
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Use a past half-open UTC range of at most 30 days."
    );
}

#[test]
fn period_limits_rounding_and_spend_stop_preserve_exact_values() {
    let start = 1_700_000_000;
    let end = 1_700_086_400;
    let mut policy = PlatformBudgetPolicy {
        period_cap: 101,
        period_start: "2023-11-14T22:13:20Z".into(),
        period_end: "2023-11-15T22:13:20Z".into(),
        warning_percent: 80,
        stop_percent: 90,
        protected_reserve: 4,
        lag_allowance: 3,
        cloud: Some(CloudSpendPolicy {
            run_rate_units_per_day: 1,
            max_observation_age_seconds: 60,
        }),
    };
    assert_eq!(policy.period_bounds(), Ok((start, end)));
    assert_eq!(
        policy.levels(),
        Ok(SpendLevels {
            warning: 80,
            stop: 90,
            disposable: 83
        })
    );
    let mut ledger = PlatformPeriodLedger::open(&policy, 2).unwrap();
    ledger
        .record_cloud(CloudObservation {
            observed_through: start,
            units: 81,
            recorded_at: start,
            settings_revision: 2,
        })
        .unwrap();
    assert_eq!(ledger.cloud_committed(&policy, start + 60), Ok(82));
    assert_eq!(
        ledger.cloud_committed(&policy, start + 61),
        Err(BudgetError::Unavailable)
    );
    let before = ledger.clone();
    let refusal = ledger
        .reserve_commitment(&policy, 2, 2, start + 1)
        .unwrap_err();
    assert_eq!(refusal.reason, BudgetError::PlatformExhausted);
    assert_eq!(
        refusal
            .closures
            .iter()
            .map(|closure| closure.reason)
            .collect::<Vec<_>>(),
        [ClosureReason::SpendWarning]
    );
    assert_eq!(ledger, before);
    assert_eq!(
        ledger.reserve_commitment(&policy, 2, 1, start + 1).unwrap()[0].reason,
        ClosureReason::SpendWarning
    );
    let refusal = ledger
        .reserve_commitment(&policy, 2, 0, start + 1)
        .unwrap_err();
    assert_eq!(refusal.closures[0].reason, ClosureReason::SpendStop);
    policy.period_end = policy.period_start.clone();
    assert_eq!(policy.period_bounds(), Err(BudgetError::InvalidPolicy));
}

#[test]
fn minute_evidence_refuses_cursor_before_source_quantity_and_preserves_wire_fields() {
    let mut event = event();
    let last = project(&event, 120).unwrap();
    assert_eq!(
        serde_json::to_value(&last.facts[0]).unwrap(),
        json!({
            "part": 2, "bucket_start": 120, "started_at": 120, "ended_at": 121,
            "quantity": {"uptime_seconds": 1, "cpu_millis_seconds": 250,
                "memory_mib_seconds": 512, "disk_gib_seconds": 8},
            "retained_home_seconds": 1
        })
    );

    event.quantity.cpu_millis_seconds += 1;
    assert_eq!(project(&event, 61), Err(UsageError::InvalidTime));
    assert_eq!(project(&event, 120), Err(UsageError::Conflict));
    event.ended_at = 9_223_372_036_854_775;
    event.allocation.cpu_millis = u32::MAX;
    assert_eq!(project(&event, 59), Err(UsageError::Overflow));

    event.ended_at = 59;
    event.quantity = UsageTotals::default();
    let empty = project(&event, 59).unwrap();
    assert!(empty.facts.is_empty());
    assert_eq!((empty.next_second, empty.complete), (59, true));
}

#[test]
fn usage_event_wire_preserves_order_and_refuses_unknown_fields() {
    let expected = concat!(
        r#"{"sandbox_id":"sbx_metered","owner":"owner-metered","revision":9,"source_seq":12,"kind":"paused","started_at":59,"ended_at":121,"#,
        r#""allocation":{"running":true,"cpu_millis":250,"memory_mib":512,"disk_gib":8},"#,
        r#""next_allocation":{"running":false,"cpu_millis":0,"memory_mib":0,"disk_gib":8},"status":"paused","#,
        r#""quantity":{"uptime_seconds":62,"cpu_millis_seconds":15500,"memory_mib_seconds":31744,"disk_gib_seconds":496}}"#,
    );
    let original = event();
    assert_eq!(serde_json::to_string(&original).unwrap(), expected);
    assert_eq!(
        serde_json::from_str::<UsageEvent>(expected).unwrap(),
        original
    );
    let with_extra = expected.replacen(r#""source_seq":12"#, r#""source_seq":12,"extra":1"#, 1);
    let error = serde_json::from_str::<UsageEvent>(&with_extra).unwrap_err();
    assert!(error.to_string().starts_with("unknown field `extra`"));
    let duplicate = expected.replacen(r#""revision":9"#, r#""revision":9,"revision":10"#, 1);
    let error = serde_json::from_str::<UsageEvent>(&duplicate).unwrap_err();
    assert!(error.to_string().starts_with("duplicate field `revision`"));
}

#[test]
fn frozen_billing_payload_keeps_midnight_ids_and_exact_limits() {
    use cma_usage::billing_payload::freeze;
    let mut event = event();
    event.started_at = 86_399;
    event.ended_at = 86_401;
    event.quantity = UsageTotals {
        uptime_seconds: 2,
        cpu_millis_seconds: 500,
        memory_mib_seconds: 1_024,
        disk_gib_seconds: 16,
    };
    let batch = freeze(&event, "https://billing.example/", "starter").unwrap();
    assert_eq!(batch.external_subscription_id, "owner-metered:starter");
    assert_eq!(batch.events.len(), 6);
    assert_eq!(
        batch.events[0],
        json!({
            "transaction_id": "cma-usage:sbx_metered:9:86399:cma_sandbox_cpu_millis_seconds",
            "external_subscription_id": "owner-metered:starter",
            "code": "cma_sandbox_cpu_millis_seconds",
            "timestamp": 86_399,
            "properties": {
                "quantity": "250", "sandbox_id": "sbx_metered", "service_code": "cma-sandbox",
                "interval_started_at": 86_399, "interval_ended_at": 86_400
            }
        })
    );
    assert_eq!(batch.events[5]["timestamp"], 86_400);
    assert_eq!(batch.events[5]["properties"]["quantity"], "8");

    event.quantity.memory_mib_seconds -= 1;
    assert_eq!(
        freeze(&event, "https://billing.example/", "starter").unwrap_err(),
        "usage_quantity_mismatch"
    );
    event.quantity.memory_mib_seconds += 1;
    let mut overflow = event.clone();
    overflow.started_at = 0;
    overflow.ended_at = u64::MAX;
    assert_eq!(
        freeze(&overflow, "https://billing.example/", "starter").unwrap_err(),
        "usage_overflow"
    );

    event.started_at = 86_402;
    assert_eq!(
        freeze(&event, "https://billing.example/", "starter").unwrap_err(),
        "invalid_usage_interval"
    );
    event.started_at = 0;
    event.ended_at = 86_400 * 1_001;
    event.allocation.running = false;
    event.allocation.cpu_millis = 0;
    event.allocation.memory_mib = 0;
    event.quantity = UsageTotals {
        disk_gib_seconds: 691_891_200,
        ..UsageTotals::default()
    };
    assert_eq!(
        freeze(&event, "https://billing.example/", "starter").unwrap_err(),
        "usage_interval_requires_manual_backfill"
    );
    event.ended_at = 86_400 * 1_000;
    event.quantity.disk_gib_seconds = 691_200_000;
    assert_eq!(
        freeze(&event, "https://billing.example/", "starter")
            .unwrap()
            .events
            .len(),
        1_000
    );
}

#[test]
fn export_receipt_and_cursor_refuse_malformed_or_unbound_evidence() {
    use cma_usage::usage_export::{
        integer, wire, CompletenessReceipt, FrozenUsageEvent, TransportError,
    };
    const ID: &str = "00000000-0000-4000-8000-000000000001";
    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let event = FrozenUsageEvent {
        event_id: ID.into(),
        stream_id: ID.into(),
        namespace: "fixture".into(),
        sequence: 3,
        digest: DIGEST.into(),
        produced_at_ms: 17,
        payload: Vec::new(),
    };
    let receipt_json = json!({
        "receipt": {
            "receipt_id": ID, "event_id": ID, "stream_id": ID, "sequence": "3",
            "payload_digest": DIGEST, "accepted_at_ms": "17", "custody": "persisted"
        },
        "processing": {
            "validation_status": "validated", "owner_status": "resolved",
            "financial_status": "nonbillable"
        }
    });
    let mut receipt = wire::receipt(&serde_json::to_vec(&receipt_json).unwrap()).unwrap();
    assert_eq!(receipt.validate(&event), Ok(()));
    receipt.sequence = "03".into();
    assert_eq!(receipt.validate(&event), Err(TransportError::Invalid));
    receipt.stream_id = "wrong".into();
    assert_eq!(receipt.validate(&event), Err(TransportError::Conflict));
    receipt.accepted_at_ms = "017".into();
    assert_eq!(receipt.validate(&event), Err(TransportError::Invalid));

    let mut completeness = CompletenessReceipt {
        statement_id: ID.into(),
        receipt_id: ID.into(),
        statement_digest: DIGEST.into(),
        accepted_at_ms: "17".into(),
        custody: "persisted".into(),
    };
    assert!(completeness.validates(ID, DIGEST));
    assert!(!completeness.validates(ID, "wrong"));
    for variant in b"0123456789abcdef" {
        let id = format!(
            "00000000-0000-4000-{}000-000000000001",
            char::from(*variant)
        );
        assert_eq!(uuid::Uuid::parse_str(&id).unwrap().get_version_num(), 4);
        completeness.receipt_id = id;
        assert!(completeness.validates(ID, DIGEST));
    }
    for bad in [
        "00000000-0000-5000-8000-000000000001",
        "00000000-0000-4000-A000-000000000001",
        "00000000000040008000000000000001",
    ] {
        completeness.receipt_id = bad.into();
        assert!(!completeness.validates(ID, DIGEST));
    }
    completeness.receipt_id = ID.into();
    completeness.accepted_at_ms = "0".into();
    assert!(!completeness.validates(ID, DIGEST));

    let mut page = json!({
        "stream_id": ID, "contiguous_custody_sequence": "3", "custody_chain_head": DIGEST,
        "contiguous_validated_sequence": "3", "validated_chain_head": DIGEST,
        "highest_received_sequence": "6", "missing_ranges":[{"first":"4", "last":"5"}],
        "next_page": "more"
    });
    let (mut cursor, next) = wire::cursor(&serde_json::to_vec(&page).unwrap(), ID).unwrap();
    assert_eq!(next.as_deref(), Some("more"));
    assert_eq!(cursor.validate(ID), Ok(3));
    cursor.missing_ranges[0].from = "3".into();
    assert_eq!(cursor.validate(ID), Err(TransportError::Invalid));
    page["next_page"] = json!("x".repeat(4096));
    assert!(wire::cursor(&serde_json::to_vec(&page).unwrap(), ID).is_ok());
    page["next_page"] = json!("x".repeat(4097));
    assert_eq!(
        wire::cursor(&serde_json::to_vec(&page).unwrap(), ID),
        Err(TransportError::Invalid)
    );
    page["next_page"] = serde_json::Value::Null;
    page["validated_chain_head"] =
        json!("0000000000000000000000000000000000000000000000000000000000000000");
    assert_eq!(
        wire::cursor(&serde_json::to_vec(&page).unwrap(), ID),
        Err(TransportError::Invalid)
    );
    assert_eq!(
        integer("9223372036854775807"),
        Ok(9_223_372_036_854_775_807)
    );
    assert_eq!(integer("9223372036854775808"), Err(TransportError::Invalid));
    assert_eq!(integer("+1"), Err(TransportError::Invalid));
    assert_eq!(integer("0"), Ok(0));
    assert_eq!(integer("42"), Ok(42));
    for bad in ["", "01", "-1", " 1", "1x", "١"] {
        assert_eq!(integer(bad), Err(TransportError::Invalid), "{bad:?}");
    }
}

#[test]
fn export_retry_honors_server_hint_and_generation_edges() {
    use cma_usage::usage_export::retry_seconds;
    assert_eq!(retry_seconds(1, None, 7), 7);
    assert_eq!(retry_seconds(0, None, 4), 1_284);
    assert_eq!(retry_seconds(i64::MIN, None, 0), 1_280);
    assert_eq!(retry_seconds(i64::MAX, Some(3_700), 0), 3_600);
    assert_eq!(retry_seconds(4, Some(41), 0), 41);
}

#[cfg(feature = "reporting")]
#[test]
fn allocated_payload_keeps_custody_and_signed_fields() {
    use cma_usage::usage_export::{
        allocated_payload,
        records::{number, Captured, ResourceSnapshot, Stream},
        EvidenceError,
    };
    let mut capture = Captured {
        stream_id: "stream".into(),
        source: event(),
        previous_revision: Some(8),
        source_gap: false,
        tracking_started_at: 59,
        complete_lifecycle: true,
        resource: ResourceSnapshot::default(),
    };
    let first = project(&capture.source, 59).unwrap();
    let fact = &first.facts[0];
    assert_eq!(
        allocated_payload::fact_value(&capture, fact, "fact"),
        Err(EvidenceError::MissingBinding)
    );
    capture.resource = ResourceSnapshot {
        runtime_id: Some("runtime".into()),
        runtime_generation: Some(4),
        home_id: Some("home".into()),
        home_generation: Some("volume-3".into()),
    };
    assert_eq!(
        allocated_payload::fact_value(&capture, fact, "fact").unwrap()["resource"],
        json!({"runtime_id":"runtime","runtime_generation":"4","home_id":"home","home_generation":"volume-3"})
    );
    let mut stream = Stream {
        id: "00000000-0000-4000-8000-000000000001".into(),
        source_epoch: "00000000-0000-4000-8000-000000000002".into(),
        namespace: "fixture".into(),
        owner: "owner-metered".into(),
        owner_issuer: "issuer".into(),
        sandbox_id: "sbx_metered".into(),
        created_at: 59,
        tracking_started_at: 59,
        capture_start: 59,
        first_revision: 9,
        last_revision: 9,
        last_ended_at: 121,
        complete_lifecycle: true,
        sequence: 0,
        previous_digest: None,
        projected_revision: None,
        resource: capture.resource.clone(),
    };
    let mut retained_stream = stream.clone();
    retained_stream.first_revision = 8;
    let mut later_fact = (*fact).clone();
    later_fact.part = 2;
    let ids = allocated_payload::Ids::for_window(
        &retained_stream,
        &capture,
        7,
        &[later_fact, (*fact).clone()],
    );
    assert_eq!(ids.opening, "fa65df51-775a-4029-9a79-290515b1e6c7");
    assert_eq!(ids.usage, "359bf119-0d30-4409-b458-b602ae574992");
    assert_eq!(
        ids.facts,
        [
            "97fedcfc-6f69-4ba8-a44a-e0e25cce6cff",
            "c7ea8483-56bd-4d1b-93a3-fa4d9c190cb1"
        ]
    );
    let empty = allocated_payload::Ids::for_window(&retained_stream, &capture, 7, &[]);
    assert_eq!(empty.opening, ids.opening);
    assert_eq!(empty.usage, ids.usage);
    assert!(empty.facts.is_empty());
    assert_eq!(
        Stream::read(&stream.document().unwrap()),
        Ok(stream.clone())
    );
    let mut prematurely_projected = stream.clone();
    prematurely_projected.sequence = 1;
    prematurely_projected.previous_digest = Some("0".repeat(64));
    prematurely_projected.projected_revision = Some(9);
    assert_eq!(
        Stream::read(&prematurely_projected.document().unwrap()),
        Err(EvidenceError::Corrupt)
    );
    assert_eq!(
        allocated_payload::opening(&stream, &capture, "event", 120),
        Err(EvidenceError::Corrupt)
    );
    assert_eq!(
        allocated_payload::opening(&stream, &capture, "event", 9_223_372_036_854_776),
        Err(EvidenceError::Corrupt)
    );
    let opening =
        allocated_payload::opening(&stream, &capture, "event", 9_223_372_036_854_775).unwrap();
    assert_eq!(opening["sequence"], "1");
    assert_eq!(opening["produced_at_ms"], "9223372036854775000");
    assert_eq!(opening["observed_at_ms"], "121000");
    assert_eq!(opening["source_cutoff_ms"], "121000");
    assert_eq!(opening["opening"]["historical_missing_ranges"], json!([]));
    stream.capture_start = 120;
    assert_eq!(
        allocated_payload::opening(&stream, &capture, "event", 121).unwrap()["opening"]
            ["historical_missing_ranges"],
        json!([{"start_ms":"59000","end_ms":"120000"}])
    );
    stream.sequence = 9_223_372_036_854_775_807;
    assert_eq!(
        allocated_payload::opening(&stream, &capture, "event", 121),
        Err(EvidenceError::Corrupt)
    );
    assert_eq!(number(9_223_372_036_854_775_807), Ok(i64::MAX));
    assert_eq!(
        number(9_223_372_036_854_775_808),
        Err(EvidenceError::Corrupt)
    );
}

#[cfg(feature = "reporting")]
#[test]
fn frozen_outbox_binds_the_canonical_payload() {
    use cma_usage::usage_export::{EvidenceError, FrozenUsageEvent};
    use mongodb::bson::{doc, spec::BinarySubtype, Binary};

    const PAYLOAD: &[u8] = br#"{"event_id":"00000000-0000-4000-8000-000000000001","owner_ref":{"subject":"owner"},"produced_at_ms":"17","producer_namespace":"fixture","sandbox_id":"sandbox","schema_version":1,"sequence":"1","stream_id":"00000000-0000-4000-8000-000000000002"}"#;
    let mut document = doc! {
        "document_schema_version": 1_i64,
        "_id": "00000000-0000-4000-8000-000000000001",
        "stream_id": "00000000-0000-4000-8000-000000000002",
        "sequence": 1_i64,
        "digest": "136d9985a3fa2468b2e5661da5472046394646cd5b155d2ec9b53919bb6dbfcc",
        "owner": "owner",
        "sandbox_id": "sandbox",
        "charge_disposition": "nonbillable_shadow",
        "payload": Binary { subtype: BinarySubtype::Generic, bytes: PAYLOAD.to_vec() },
    };
    let frozen = FrozenUsageEvent::read(&document).unwrap();
    assert_eq!(frozen.namespace, "fixture");
    assert_eq!(frozen.produced_at_ms, 17);
    assert_eq!(frozen.payload, PAYLOAD);
    document.insert("owner", "other");
    assert_eq!(
        FrozenUsageEvent::read(&document).unwrap_err(),
        EvidenceError::Corrupt
    );
    document.insert("owner", "owner");
    document.insert("digest", "other");
    assert_eq!(
        FrozenUsageEvent::read(&document).unwrap_err(),
        EvidenceError::Corrupt
    );
}

#[cfg(feature = "reporting")]
mod allocated_projection;

#[cfg(feature = "reporting")]
mod inventory;
