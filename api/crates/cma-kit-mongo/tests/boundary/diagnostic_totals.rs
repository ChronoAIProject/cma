use cma_kit_mongo::diagnostics::{
    checkout_admission, command_label, connection_id, connection_key, connection_port,
    diagnostic_detail, diagnostic_retention, diagnostic_sample_ordinal, exception_label,
    next_wake_delay_ns, pool_latency_bucket, record_pool_latency, sample_wake_lag, Group,
    PoolLatencySample, Summary,
};
use mongodb::options::ServerAddress;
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

#[test]
fn connection_pairing_preserves_driver_addresses_and_numeric_bounds() {
    use std::{
        collections::hash_map::DefaultHasher,
        hash::{Hash, Hasher},
    };

    for (value, expected) in [
        (i64::MIN, None),
        (-1, None),
        (0, Some(0)),
        (4_294_967_295, Some(u32::MAX)),
        (4_294_967_296, None),
        (i64::MAX, None),
    ] {
        assert_eq!(connection_id(value), expected);
    }
    for (value, expected) in [
        (i64::MIN, None),
        (-1, None),
        (0, Some(0)),
        (65_535, Some(u16::MAX)),
        (65_536, None),
        (i64::MAX, None),
    ] {
        assert_eq!(connection_port(value), expected);
    }

    let host = "fixture.example";
    let id = 8;
    for (configured, reported) in [(None, 27017u16), (Some(0), 0), (Some(65_535), 65_535)] {
        let address = ServerAddress::Tcp {
            host: host.into(),
            port: configured,
        };
        let mut original = DefaultHasher::new();
        (&address, id).hash(&mut original);
        let expected = original.finish();
        assert_eq!(connection_key(&address, id), expected);
        assert_eq!(connection_key(&(host, reported), id), expected);
    }

    #[cfg(unix)]
    {
        let path = std::path::Path::new("/tmp/fixture.sock");
        let address = ServerAddress::Unix { path: path.into() };
        let mut original = DefaultHasher::new();
        (&address, id).hash(&mut original);
        let expected = original.finish();
        assert_eq!(connection_key(&address, id), expected);
        assert_eq!(connection_key(path, id), expected);
    }
}

#[test]
fn pool_checkout_preserves_capacity_and_per_server_occupancy() {
    for (incomplete, tracked, tracking_limit, by_server, server_limit, expected) in [
        (false, 0, 4096, 0, 0, ("at_limit", true)),
        (false, 0, 4096, 0, 1, ("at_limit", true)),
        (false, 4095, 4096, 0, 2, ("below_limit", true)),
        (false, 4095, 4096, 1, 2, ("at_limit", true)),
        (false, 4096, 4096, 0, 2, ("unknown", false)),
        (false, 4097, 4096, 0, 2, ("unknown", false)),
        (true, 0, 4096, 0, 2, ("unknown", true)),
        (true, 4096, 4096, 2, 2, ("unknown", false)),
        (false, 0, 0, 0, 2, ("unknown", false)),
        (false, 0, 4096, usize::MAX, u32::MAX, ("at_limit", true)),
    ] {
        assert_eq!(
            checkout_admission(incomplete, tracked, tracking_limit, by_server, server_limit),
            expected,
        );
    }
}

#[test]
fn pool_latency_keeps_the_exact_buckets_and_saturating_counts() {
    let limits = [1_000, 5_000, 25_000, 100_000, 250_000, 1_000_000];
    assert_eq!(pool_latency_bucket(0), 0);
    for (index, limit) in limits.into_iter().enumerate() {
        assert_eq!(pool_latency_bucket(limit), index);
        assert_eq!(pool_latency_bucket(limit + 1), index + 1);
    }
    assert_eq!(pool_latency_bucket(u64::MAX), 6);

    let mut sample = PoolLatencySample {
        count: u64::MAX - 1,
        failures: u64::MAX - 1,
        total_us: u64::MAX - 1,
        max_us: 5_000,
        buckets: [1, 2, 3, 4, 5, 6, u64::MAX],
    };
    record_pool_latency(&mut sample, 1_001, false);
    assert_eq!(
        sample,
        PoolLatencySample {
            count: u64::MAX,
            failures: u64::MAX - 1,
            total_us: u64::MAX,
            max_us: 5_000,
            buckets: [1, 3, 3, 4, 5, 6, u64::MAX],
        },
    );
    record_pool_latency(&mut sample, u128::MAX, true);
    record_pool_latency(&mut sample, 0, true);
    assert_eq!(
        sample,
        PoolLatencySample {
            count: u64::MAX,
            failures: u64::MAX,
            total_us: u64::MAX,
            max_us: u64::MAX,
            buckets: [2, 3, 3, 4, 5, 6, u64::MAX],
        },
    );
}

#[tokio::test(start_paused = true)]
async fn wake_timer_preserves_phase_and_skips_missed_wakes() {
    use tokio::{
        sync::mpsc::{self, error::TryRecvError},
        time::{advance, Instant},
    };

    assert_eq!(next_wake_delay_ns(0), 1_000_000_000);
    assert_eq!(next_wake_delay_ns(999_999_999), 1);
    assert_eq!(next_wake_delay_ns(1_000_000_000), 1_000_000_000);
    assert_eq!(next_wake_delay_ns(2_500_000_000), 500_000_000);
    assert_eq!(next_wake_delay_ns(u128::MAX), 231788545);

    let start = Instant::now();
    let (wakes, mut received) = mpsc::unbounded_channel();
    let sampler = tokio::spawn(sample_wake_lag(move |now, lag| {
        wakes.send((now, lag)).unwrap();
    }));
    tokio::task::yield_now().await;
    assert_eq!(received.try_recv(), Err(TryRecvError::Empty));

    advance(Duration::from_millis(3_500)).await;
    tokio::task::yield_now().await;
    assert_eq!(
        received.try_recv(),
        Ok((
            start + Duration::from_millis(3_500),
            Duration::from_millis(2_500),
        )),
    );
    assert_eq!(received.try_recv(), Err(TryRecvError::Empty));

    advance(Duration::from_millis(499)).await;
    tokio::task::yield_now().await;
    assert_eq!(received.try_recv(), Err(TryRecvError::Empty));

    advance(Duration::from_millis(1)).await;
    tokio::task::yield_now().await;
    assert_eq!(
        received.try_recv(),
        Ok((start + Duration::from_secs(4), Duration::ZERO)),
    );

    sampler.abort();
    assert!(sampler.await.unwrap_err().is_cancelled());
    advance(Duration::from_secs(5)).await;
    assert_eq!(received.try_recv(), Err(TryRecvError::Disconnected));
}

#[test]
fn diagnostic_sampling_and_retention_preserve_wrap_and_thresholds() {
    assert_eq!(diagnostic_sample_ordinal(0, 100), (1, false));
    assert_eq!(diagnostic_sample_ordinal(99, 100), (100, true));
    assert_eq!(diagnostic_sample_ordinal(u64::MAX, 100), (0, true));
    assert_eq!(diagnostic_sample_ordinal(7, 0), (8, false));
    assert_eq!(diagnostic_sample_ordinal(u64::MAX, 0), (0, true));

    assert_eq!(diagnostic_retention(2, 3, 7), (true, 7));
    assert_eq!(diagnostic_retention(3, 3, 7), (false, 8));
    assert_eq!(diagnostic_retention(3, 3, u64::MAX), (false, u64::MAX));
    assert_eq!(diagnostic_retention(0, 0, 0), (false, 1));

    assert_eq!(diagnostic_detail(false, 99, 100, false), (false, false));
    assert_eq!(diagnostic_detail(true, 1, 100, false), (true, false));
    assert_eq!(diagnostic_detail(false, 100, 100, false), (true, true));
    assert_eq!(diagnostic_detail(false, 1, 100, true), (true, true));
    assert_eq!(diagnostic_detail(false, 0, 0, false), (true, true));
}

#[test]
fn periodic_diagnostics_without_runtime_returns_no_task() {
    use cma_kit_mongo::diagnostics::start_periodic_diagnostics;
    let state = std::sync::Arc::new(());
    assert!(start_periodic_diagnostics(&state, |_| panic!("there is no runtime")).is_none());
}

#[tokio::test(start_paused = true)]
async fn periodic_diagnostics_skips_initial_and_missed_ticks() {
    use cma_kit_mongo::diagnostics::start_periodic_diagnostics;
    use std::sync::Arc;
    use tokio::{
        sync::mpsc::{self, error::TryRecvError},
        time::{advance, Instant},
    };

    let state = Arc::new(17u32);
    let started = Instant::now();
    let (sent, mut received) = mpsc::unbounded_channel();
    let task = start_periodic_diagnostics(&state, move |state| {
        sent.send((*state, started.elapsed())).unwrap();
    })
    .unwrap();

    tokio::task::yield_now().await;
    assert_eq!(received.try_recv(), Err(TryRecvError::Empty));
    advance(Duration::from_secs(9)).await;
    assert_eq!(received.try_recv(), Err(TryRecvError::Empty));
    advance(Duration::from_secs(1)).await;
    assert_eq!(received.recv().await, Some((17, Duration::from_secs(10))));

    advance(Duration::from_secs(35)).await;
    assert_eq!(received.recv().await, Some((17, Duration::from_secs(45))));
    tokio::task::yield_now().await;
    assert_eq!(received.try_recv(), Err(TryRecvError::Empty));
    advance(Duration::from_secs(5)).await;
    assert_eq!(received.recv().await, Some((17, Duration::from_secs(50))));

    drop(state);
    advance(Duration::from_secs(10)).await;
    task.await.unwrap();
    assert_eq!(received.try_recv(), Err(TryRecvError::Disconnected));
}
