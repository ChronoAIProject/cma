use super::{
    agent_log_legacy_proof::{agent_at, UnansweredStore},
    agent_log_segment_readback::published,
};
use cma_core_store::agent_log_segments::{
    log_store::{agent_database, SegmentLogStore},
    retention, schema,
    schema::rules::*,
    telemetry::{self, rules::*},
    COLLECTIONS,
};
use layer2_core::StoreError;

#[tokio::test]
async fn an_unanswered_inventory_changes_nothing() {
    let store = UnansweredStore::new(true).await;
    let database = agent_database(&store);
    let unavailable = |error| matches!(error, StoreError::Unavailable(_));
    assert!(unavailable(schema::verify(&database).await.unwrap_err()));
    let pending = schema::pending_count(&database).await;
    assert!(unavailable(pending.unwrap_err()));
    let applied = schema::apply_next(&database).await;
    assert!(unavailable(applied.unwrap_err()));
    let mut session = store.client().start_session().await.unwrap();
    let retained = retention::required(&store, "sandbox", &mut session).await;
    assert!(retained.is_err(), "an unread Agent is not released");
}

#[test]
fn an_inventory_is_complete_or_unused() {
    use SchemaCollection::{Admissions, Evidence, Gates, Heads, Publications, Recovery, Unlisted};
    let listed: Vec<_> = COLLECTIONS
        .iter()
        .map(|name| schema_collection(name))
        .collect();
    assert_eq!(listed.len(), 9);
    assert_eq!(
        (listed[0], listed[2], listed[4]),
        (Heads, Publications, Evidence)
    );
    assert_eq!(listed[6..], [Gates, Admissions, Recovery]);
    assert_eq!(schema_collection("agent_log_head"), Unlisted);
    for (collection, extras) in [
        (Heads, [true, false, false, false, false, false]),
        (Publications, [true, false, false, true, false, false]),
        (Evidence, [false, true, false, false, true, false]),
        (
            SchemaCollection::Audits,
            [false, false, true, false, false, false],
        ),
        (Admissions, [false, false, false, false, false, true]),
        (Gates, [false; 6]),
    ] {
        let found = schema_extras(collection);
        let found = [
            found.previous_seal,
            found.record,
            found.captured_source,
            found.agent_digest,
            found.output_change,
            found.admission_key,
        ];
        assert_eq!(found, extras, "{collection:?}");
    }

    let names = ["agents", "agent_log_gates", "agent_log_heads"].map(String::from);
    assert_eq!(present_collections(&names, COLLECTIONS), 2);
    assert_eq!(present_collections(&[], COLLECTIONS), 0);
    assert_eq!(inventory_check(0, 9), InventoryCheck::Agents);
    assert_eq!(inventory_check(2, 9), InventoryCheck::Partial);
    assert_eq!(inventory_check(9, 9), InventoryCheck::Steps);
    use InventoryObservation::{Agents, Partial, Steps};
    let accepted = [
        Agents { segmented: false },
        Agents { segmented: true },
        Steps { pending: 0 },
        Steps { pending: 1 },
        Partial,
    ];
    assert_eq!(
        accepted.map(inventory_accepted),
        [true, false, true, false, false]
    );
}

#[test]
fn an_existing_index_is_kept_or_refused() {
    let found = InstalledCollection {
        same_validator: true,
        strict: true,
        refuses_writes: true,
        collated: false,
        capped: None,
    };
    let plan = |change: fn(&mut InstalledCollection)| {
        let mut changed = found;
        change(&mut changed);
        collection_plan(Some(changed))
    };
    assert_eq!(collection_plan(None), CollectionPlan::Create);
    assert_eq!(plan(|_| ()), CollectionPlan::CompareIndexes);
    assert_eq!(
        plan(|found| found.capped = Some(false)),
        CollectionPlan::CompareIndexes
    );
    for change in [
        (|found| found.same_validator = false) as fn(&mut InstalledCollection),
        |found| found.strict = false,
        |found| found.refuses_writes = false,
        |found| found.collated = true,
        |found| found.capped = Some(true),
    ] {
        assert_eq!(plan(change), CollectionPlan::Refuse);
    }

    // The primary index is 0. A defined index has its own name and keys.
    let accepted =
        |rows: &[(u8, u8)]| index_inventory_accepted(rows, |row| row.0 == 0, |row| *row == (1, 1));
    assert!(accepted(&[(1, 1), (0, 0)]) && accepted(&[(0, 0)]));
    assert!(!accepted(&[(1, 1)]), "no primary index");
    assert!(!accepted(&[(0, 0), (0, 0)]), "two primary indexes");
    assert!(!accepted(&[(0, 0), (1, 2)]), "an unknown index");
    let step =
        |rows: &[(u8, u8)]| index_step(rows, |row| (row.0 == 1, row.1 == 1), |row| *row == (1, 1));
    assert_eq!(step(&[(0, 0)]), IndexStep::Create);
    assert_eq!(step(&[(0, 0), (1, 1)]), IndexStep::Installed);
    assert_eq!(step(&[(1, 2)]), IndexStep::Refuse, "same keys, other name");
    assert_eq!(step(&[(2, 1)]), IndexStep::Refuse, "same name, other keys");
    assert_eq!(step(&[(1, 1), (2, 1)]), IndexStep::Refuse, "a second index");

    let flags = IndexFlags {
        unique: None,
        sparse: None,
        hidden: None,
    };
    let compared = IndexComparison {
        same_keys: true,
        same_name: true,
        same_filter: true,
        same_expiry: true,
        same_collation: true,
        installed: flags,
        defined: IndexFlags {
            unique: Some(false),
            ..flags
        },
    };
    let matched = |change: fn(&mut IndexComparison)| {
        let mut changed = compared;
        change(&mut changed);
        index_matches(Some(changed))
    };
    assert!(matched(|_| ()) && !index_matches(None));
    for change in [
        (|index| index.same_keys = false) as fn(&mut IndexComparison),
        |index| index.same_name = false,
        |index| index.same_filter = false,
        |index| index.same_expiry = false,
        |index| index.same_collation = false,
        |index| index.installed.unique = Some(true),
        |index| index.installed.sparse = Some(true),
        |index| index.installed.hidden = Some(true),
    ] {
        assert!(!matched(change));
    }
    assert!(primary_unique(None) && primary_unique(Some(true)) && !primary_unique(Some(false)));

    let collation = |installed: Option<&u8>, defined: Option<&u8>| {
        collations_match(
            installed,
            defined,
            |value| *value == 0,
            |left, right| left == right,
        )
    };
    assert!(collation(None, None) && collation(None, Some(&0)) && collation(Some(&1), Some(&1)));
    assert!(!collation(None, Some(&1)) && !collation(Some(&0), None));
    assert!(!collation(Some(&0), Some(&1)));
}

#[test]
fn segment_work_is_named_without_its_content() {
    let start = |phase, rollover| {
        let start = phase_start(phase, rollover);
        (start.in_flight, start.rollover)
    };
    assert_eq!(start("reconcile", false), (true, "no"));
    assert_eq!(start("persist", true), (false, "yes"));
    let named = [
        WorkResult::Done,
        WorkResult::Recorded,
        WorkResult::Unknown,
        WorkResult::Conflict,
        WorkResult::SequenceConflict,
        WorkResult::Corrupt,
        WorkResult::Unavailable,
        WorkResult::OtherRefusal,
        WorkResult::Driver,
    ]
    .map(work_outcome);
    let expected = [
        "ok",
        "recorded",
        "unknown",
        "conflict",
        "conflict",
        "integrity",
        "unavailable",
        "refused",
        "driver",
    ];
    assert_eq!(named, expected);
    assert_eq!(evidence_lag(10, 12), (2, "behind"));
    assert_eq!(evidence_lag(12, 10), (2, "ahead"));
    assert_eq!(evidence_lag(7, 7), (0, "behind"));
    assert_eq!(evidence_lag(i64::MAX, i64::MIN), (u64::MAX, "ahead"));
}

#[test]
fn segment_work_sees_every_refusal_as_its_own_kind() {
    super::agent_log_refusals::assert_refusals(
        |refusal| format!("{:?}", telemetry::domain_result(refusal)),
        &[
            ("Conflict", "Conflict"),
            ("SequenceConflict", "SequenceConflict"),
            ("Corrupt", "Corrupt"),
            ("Unavailable", "Unavailable"),
        ],
        "OtherRefusal",
    );
}

#[test]
fn a_source_reports_each_of_its_sizes_once() {
    let (mut head, _) = published(&agent_at(4));
    head.active_count = 2;
    head.active_bytes = 101;
    head.lifetime_bytes = 303;
    head.active_ordinal = 5;
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    metrics::with_local_recorder(&recorder, || telemetry::source(&head));
    let text = recorder.handle().render();
    let sizes = [
        ("active_bytes", 101),
        ("active_entries", 2),
        ("lifetime_bytes", 303),
        ("lifetime_entries", 4),
        ("closed_segments", 5),
    ];
    for (quantity, size) in sizes {
        let name = |part| format!("cma_agent_log_segment_source_{part}{{quantity=\"{quantity}\"}}");
        assert!(
            text.contains(&format!("{} {size}\n", name("sum"))),
            "{text}"
        );
        assert!(text.contains(&format!("{} 1\n", name("count"))), "{text}");
    }
    assert_eq!(
        text.matches("cma_agent_log_segment_source_count").count(),
        sizes.len()
    );
}
