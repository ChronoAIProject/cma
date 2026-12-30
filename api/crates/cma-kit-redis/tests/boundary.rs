use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};

use cma_kit_redis::{
    breaker::{
        bounded_millis, initial_retry, may_publish, retry_after_failure, retry_due, retry_wait,
    },
    wake::{decode, encode, topic_wake, wake_deadline},
    AddressPart, WakeConfig, WakeConfigError,
};
use metrics::{
    Counter, CounterFn, Gauge, Histogram, Key, KeyName, Metadata, Recorder, SharedString, Unit,
};

#[test]
fn address_parts_refuse_separators_and_overflow() {
    for value in ["sandbox.1", "replica_2-a", &"x".repeat(64)] {
        assert!(AddressPart::parse(value).is_some(), "{value:?}");
    }
    for value in ["", "west:2", "west*2", "west?2", "wést", &"x".repeat(65)] {
        assert!(AddressPart::parse(value).is_none(), "{value:?}");
    }
}

#[derive(Default)]
struct Count(AtomicU64);

impl CounterFn for Count {
    fn increment(&self, value: u64) {
        self.0.fetch_add(value, Ordering::Relaxed);
    }

    fn absolute(&self, value: u64) {
        self.0.fetch_max(value, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct CounterCapture {
    keys: Mutex<Vec<Key>>,
    count: Arc<Count>,
}

impl Recorder for CounterCapture {
    fn describe_counter(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_gauge(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_histogram(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}

    fn register_counter(&self, key: &Key, _: &Metadata<'_>) -> Counter {
        self.keys.lock().unwrap().push(key.clone());
        Counter::from_arc(self.count.clone())
    }

    fn register_gauge(&self, _: &Key, _: &Metadata<'_>) -> Gauge {
        Gauge::noop()
    }

    fn register_histogram(&self, _: &Key, _: &Metadata<'_>) -> Histogram {
        Histogram::noop()
    }
}

#[test]
fn wake_offer_records_invalid_shard() {
    let replica = AddressPart::parse("receiver").unwrap();
    let (publisher, _driver) = WakeConfig::parse("redis://127.0.0.1:6380", "trial")
        .unwrap()
        .wake_pair(replica.clone(), 8);
    let capture = CounterCapture::default();
    metrics::with_local_recorder(&capture, || {
        publisher.offer(&replica, 7);
        publisher.offer(&replica, 8);
    });

    let keys = capture.keys.lock().unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].name(), "cma_wake_transport_total");
    let labels: Vec<_> = keys[0]
        .labels()
        .map(|label| (label.key(), label.value()))
        .collect();
    assert_eq!(labels, [("outcome", "invalid_shard")]);
    assert_eq!(capture.count.0.load(Ordering::Relaxed), 1);
}

#[test]
fn wake_offer_records_full_and_closed_queue() {
    let replica = AddressPart::parse("receiver").unwrap();
    let (publisher, driver) = WakeConfig::parse("redis://127.0.0.1:6380", "trial")
        .unwrap()
        .wake_pair(replica.clone(), 8);
    let capture = CounterCapture::default();
    metrics::with_local_recorder(&capture, || {
        for _ in 0..64 {
            publisher.offer(&replica, 7);
        }
        assert_eq!(capture.count.0.load(Ordering::Relaxed), 0);

        publisher.offer(&replica, 7);
        assert_eq!(capture.count.0.load(Ordering::Relaxed), 1);

        drop(driver);
        publisher.offer(&replica, 7);
        assert_eq!(capture.count.0.load(Ordering::Relaxed), 2);
    });

    let keys = capture.keys.lock().unwrap();
    assert_eq!(keys.len(), 2);
    for key in keys.iter() {
        assert_eq!(key.name(), "cma_wake_transport_total");
        let labels: Vec<_> = key
            .labels()
            .map(|label| (label.key(), label.value()))
            .collect();
        assert_eq!(labels, [("outcome", "publish_drop")]);
    }
}

#[test]
fn endpoint_validation_is_offline_and_returns_redacted_errors() {
    assert!(WakeConfig::parse("redis://127.0.0.1:6380", "test").is_ok());
    assert!(WakeConfig::parse("rediss://127.0.0.1:6380", "test").is_ok());
    assert_eq!(
        WakeConfig::parse("rediss://127.0.0.1:6380/#insecure", "test").err(),
        Some(WakeConfigError::Endpoint),
    );
    assert_eq!(
        WakeConfig::parse("https://example.test/", "test").err(),
        Some(WakeConfigError::Endpoint),
    );
    assert_eq!(
        WakeConfig::parse("redis://127.0.0.1:6380", "test:other").err(),
        Some(WakeConfigError::Address),
    );
    let prefix = "redis://";
    let authority = "@127.0.0.1:6380";
    let filler = "x".repeat(2048 - prefix.len() - authority.len());
    let endpoint = format!("{prefix}{filler}{authority}");
    assert!(WakeConfig::parse(&endpoint, "test").is_ok());
    assert_eq!(
        WakeConfig::parse(&format!("{endpoint}/"), "test").err(),
        Some(WakeConfigError::Endpoint),
    );
}

#[test]
fn topic_projection_uses_the_exact_subscribed_address() {
    let own = b"wake:v1:trial.1:receiver-a";
    assert_eq!(topic_wake(own, own, &[1, 1, 0, 7], 8), Some(7));
    assert_eq!(topic_wake(own, own, &[1, 1, 0, 8], 8), None);
    assert_eq!(
        topic_wake(b"wake:v1:trial.1:receiver-b", own, &[1, 1, 0, 7], 8),
        None
    );
    assert_eq!(
        topic_wake(b"wake:v1:trial.1:receiver", own, &[1, 1, 0, 7], 8),
        None
    );
}

#[test]
fn wake_round_trip_refuses_unknown_and_extra_bytes() {
    assert_eq!(encode(1023, 1024), Some([1, 1, 3, 255]));
    assert_eq!(encode(1024, 1024), None);
    assert_eq!(encode(0, 0), None);
    assert_eq!(decode(&[1, 1, 1, 2], 1024), Some(258));
    for packet in [
        &[1, 1, 4, 0][..],
        &[1, 1, 1, 2, 0],
        &[1, 1, 1],
        &[2, 1, 1, 2],
        &[1, 2, 1, 2],
    ] {
        assert_eq!(decode(packet, 1024), None, "{packet:?}");
    }
}

#[test]
fn notification_gate_keeps_one_hundred_milliseconds() {
    assert_eq!(wake_deadline(199, 200), None);
    assert_eq!(wake_deadline(200, 200), Some(300));
    assert_eq!(wake_deadline(u64::MAX - 100, 200), Some(u64::MAX));
    assert_eq!(wake_deadline(u64::MAX - 99, 200), None);
}

#[test]
fn publication_requires_queue_time_and_retry_readiness() {
    assert!(may_publish(1, 250, 250));
    assert!(may_publish(u128::MAX, u64::MAX, u64::MAX - 1));
    assert!(!may_publish(0, 250, 250));
    assert!(!may_publish(50, 249, 250));
    assert!(!may_publish(1, u64::MAX, u64::MAX));
}

#[test]
fn retry_bounds_and_saturation_are_exact() {
    assert_eq!(bounded_millis(871), 871);
    assert_eq!(bounded_millis(u64::MAX as u128), u64::MAX);
    assert_eq!(bounded_millis(u64::MAX as u128 + 1), u64::MAX);
    assert_eq!(bounded_millis(u128::MAX), u64::MAX);
    let start = initial_retry();
    assert_eq!((start.due_at, start.delay_ms), (0, 250));
    for (previous, deadline, next) in [
        (0, 267, 500),
        (250, 267, 500),
        (500, 517, 1_000),
        (1_000, 1_017, 2_000),
        (1_500, 1_517, 2_000),
        (2_001, 2_017, 2_000),
    ] {
        let retry = retry_after_failure(17, previous);
        assert_eq!((retry.due_at, retry.delay_ms), (deadline, next));
        assert!(retry_due(deadline, retry.due_at));
        assert!(!retry_due(deadline - 1, retry.due_at));
        assert_eq!(retry_wait(deadline - 1, retry.due_at), Some(1));
        assert_eq!(retry_wait(deadline, retry.due_at), Some(0));
        assert_eq!(retry_wait(deadline + 1, retry.due_at), Some(0));
    }
    let saturated = retry_after_failure(u64::MAX - 4, 250);
    assert_eq!(saturated.due_at, u64::MAX);
    assert!(!retry_due(u64::MAX, saturated.due_at));
    assert_eq!(retry_wait(250, saturated.due_at), None);
}
