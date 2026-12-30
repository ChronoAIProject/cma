use cma_kit_mongo::diagnostics::{command_label, exception_label, Group, Summary};
use std::{collections::HashMap, sync::Arc, time::Duration};

fn group(route: impl Into<Arc<str>>, metric: &'static str) -> Group {
    Group {
        pool: "fixture",
        route: route.into(),
        worker: "worker",
        phase: "phase",
        command: "find",
        collection: "rows",
        metric,
    }
}

#[test]
fn diagnostic_totals_keep_existing_groups_and_saturate() {
    let mut summary = Summary::default();
    for index in 0..1024 {
        assert!(summary
            .record(
                group(format!("row-{index}"), "command"),
                true,
                Duration::ZERO,
                None,
                false,
            )
            .is_none());
    }
    assert!(summary
        .record(
            group("row-0", "command"),
            false,
            Duration::from_nanos(1500),
            Some(0),
            true,
        )
        .is_none());
    for (metric, duration, docs, failed) in [
        ("command", Duration::MAX, Some(u64::MAX), true),
        ("command", Duration::from_micros(1), Some(7), false),
        ("hold", Duration::from_nanos(999), None, true),
    ] {
        assert!(summary
            .record(group("new", metric), false, duration, docs, failed)
            .is_none());
    }

    let rows: HashMap<_, _> = summary
        .drain()
        .into_rows()
        .map(|row| ((row.key.route.clone(), row.key.metric), row))
        .collect();
    assert_eq!(rows.len(), 1026);
    let existing = &rows[&(Arc::from("row-0"), "command")].value;
    assert_eq!(
        (existing.count, existing.total_us, existing.max_us),
        (2, 1, 1)
    );
    assert_eq!(
        (
            existing.docs,
            existing.docs_known,
            existing.outcomes_unknown,
            existing.failures
        ),
        (0, 1, 1, 1)
    );
    assert_eq!(existing.duration_buckets, [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);

    let command = &rows[&(Arc::from("overflow"), "command")];
    assert_eq!(command.key.pool, "fixture");
    for value in [
        command.key.worker,
        command.key.phase,
        command.key.command,
        command.key.collection,
    ] {
        assert_eq!(value, "overflow");
    }
    let value = &command.value;
    assert_eq!(
        (value.count, value.total_us, value.max_us),
        (2, u64::MAX, u64::MAX)
    );
    assert_eq!(
        (
            value.docs,
            value.docs_known,
            value.outcomes_unknown,
            value.failures
        ),
        (u64::MAX, 2, 2, 1)
    );
    assert_eq!(value.duration_buckets, [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);

    let hold = &rows[&(Arc::from("overflow"), "hold")].value;
    assert_eq!((hold.count, hold.total_us, hold.max_us), (1, 0, 0));
    assert_eq!(
        (
            hold.docs,
            hold.docs_known,
            hold.outcomes_unknown,
            hold.failures
        ),
        (0, 0, 0, 1)
    );
    assert!(summary.drain().into_rows().next().is_none());
}

#[test]
fn diagnostic_labels_keep_only_known_driver_names() {
    for known in [
        "hello",
        "ping",
        "find",
        "getMore",
        "killCursors",
        "aggregate",
        "count",
        "distinct",
        "insert",
        "update",
        "delete",
        "findAndModify",
        "commitTransaction",
        "abortTransaction",
        "listCollections",
        "listIndexes",
        "createIndexes",
        "collMod",
        "create",
        "drop",
        "dropDatabase",
    ] {
        assert_eq!(command_label(known), known);
    }
    for unknown in ["", "Find", "find ", "mapReduce", "private-command"] {
        assert_eq!(command_label(unknown), "other");
    }

    for (class, expected) in [
        ("Authentication", "authentication"),
        ("Bson", "bson"),
        ("BsonDeserialization", "bson"),
        ("BsonSerialization", "bson"),
        ("Command", "command"),
        ("ConnectionPoolCleared", "pool_cleared"),
        ("DnsResolve", "dns"),
        ("InvalidResponse", "invalid_response"),
        ("Io", "io"),
        ("ServerSelection", "server_selection"),
        ("Transaction", "transaction"),
        ("Write", "write"),
        ("", "other"),
        ("command", "other"),
        ("Command ", "other"),
        ("private-exception", "other"),
    ] {
        assert_eq!(exception_label(class), expected);
    }
}
