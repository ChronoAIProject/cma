use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use layer2_core::guild_shares::work::{
    GuildWorkChange, GuildWorkEvent, GuildWorkEventsUnavailable, InMemoryGuildWorkEventStore,
};
use ring::hmac;
use serde_json::json;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};
use DeliveryOutcome::{Accepted, Malformed, Unauthentic, Unavailable};

/// A secret as Guild writes one, its key 32 bytes of `fill`.
fn secret(fill: u8) -> String {
    format!("whsec_{}", STANDARD.encode([fill; 32]))
}

/// The secret this service is configured with, and one it is not.
fn ours() -> String {
    secret(1)
}

fn theirs() -> String {
    secret(2)
}

const RUNTIME: &str = "rtm_01kd2yq6v8w3x5z7a9b1c2d3e9";
const WORKSPACE: &str = "wsp_01kd2yq6v8w3x5z7a9b1c2d3e4";
const DELIVERY: &str = "dlv_01kd2yq6v8w3x5z7a9b1c2d3e4";
/// 2026-12-22T08:00:00Z
const NOW: u64 = 1_797_926_400;

/// A store that counts what it is asked and can be slow.
#[derive(Default)]
struct Watched {
    rows: InMemoryGuildWorkEventStore,
    asked: AtomicUsize,
    slow: Mutex<Option<Duration>>,
}

#[async_trait]
impl GuildWorkEventStore for Watched {
    async fn record(&self, events: &[GuildWorkEvent]) -> Result<usize, GuildWorkEventsUnavailable> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let slow = *self.slow.lock().unwrap();
        if let Some(slow) = slow {
            tokio::time::sleep(slow).await;
        }
        self.rows.record(events).await
    }
}

struct Guild {
    intake: GuildEventIntake,
    store: Arc<Watched>,
    secrets: Arc<Mutex<Option<String>>>,
    keys_read: Arc<AtomicUsize>,
}

impl Guild {
    fn new() -> Self {
        let store = Arc::new(Watched::default());
        let secrets = Arc::new(Mutex::new(Some(ours())));
        let keys_read = Arc::new(AtomicUsize::new(0));
        let (configured, read) = (secrets.clone(), keys_read.clone());
        let keys = move || {
            read.fetch_add(1, Ordering::SeqCst);
            let secrets = configured.lock().unwrap().clone()?;
            signature::keys(&secrets)
        };
        let mut intake = GuildEventIntake::new(keys, RUNTIME.into(), store.clone());
        intake.clock = Box::new(|| UNIX_EPOCH + Duration::from_secs(NOW));
        Self {
            intake,
            store,
            secrets,
            keys_read,
        }
    }

    async fn given(&self, headers: &[(&str, &str)], body: &[u8]) -> DeliveryOutcome {
        let headers: Vec<(String, String)> = headers
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        let delivery = SignedDelivery {
            headers: &headers,
            body,
        };
        self.intake.deliver(delivery).await
    }

    /// Delivers `body` as Guild would, signed now with `secret`.
    async fn sent(&self, secret: &str, body: &[u8]) -> DeliveryOutcome {
        let at = NOW.to_string();
        let signed = signed(secret, DELIVERY, &at, body);
        self.given(&headers(DELIVERY, &at, &signed), body).await
    }

    fn asked(&self) -> usize {
        self.store.asked.load(Ordering::SeqCst)
    }

    fn rows(&self) -> Vec<GuildWorkEvent> {
        self.store.rows.rows()
    }
}

fn signed(secret: &str, id: &str, timestamp: &str, body: &[u8]) -> String {
    let key = signature::keys(secret).unwrap().remove(0);
    let key = hmac::Key::new(hmac::HMAC_SHA256, &key);
    let message = [id.as_bytes(), b".", timestamp.as_bytes(), b".", body].concat();
    format!("v1,{}", STANDARD.encode(hmac::sign(&key, &message)))
}

fn headers<'a>(id: &'a str, timestamp: &'a str, signed: &'a str) -> [(&'a str, &'a str); 3] {
    [
        ("webhook-id", id),
        ("webhook-timestamp", timestamp),
        ("webhook-signature", signed),
    ]
}

fn offered(id: &str) -> serde_json::Value {
    json!({"specversion": "1.0", "id": id, "type": "work_item.offered",
        "workspaceid": WORKSPACE, "sequence": "0000000000000000042",
        "data": {"work_item": {"id": "wrk_1"}, "offer": 1,
            "candidates": [{"type": "agent", "id": "agt_1"}]}})
}

fn batch(events: &[serde_json::Value]) -> Vec<u8> {
    serde_json::Value::from(events.to_vec())
        .to_string()
        .into_bytes()
}

#[tokio::test]
async fn a_signed_batch_is_stored_before_it_is_accepted_and_only_once() {
    let guild = Guild::new();
    let unknown = json!({"id": "evt_2", "type": "work_item.unclaimed",
        "workspaceid": WORKSPACE, "data": {"work_item": {"id": "wrk_1"}}});
    let body = batch(&[offered("evt_1"), unknown, json!({"type": "nameless"})]);
    assert_eq!(guild.sent(&ours(), &body).await, Accepted);
    let expected = GuildWorkEvent {
        event_id: "evt_1".into(),
        guild_workspace_id: WORKSPACE.into(),
        sequence: Some(42),
        change: GuildWorkChange::WorkOffered {
            work_item_id: "wrk_1".into(),
            candidates: vec!["agt_1".into()],
        },
    };
    assert_eq!(guild.rows(), vec![expected]);

    // The same delivery again, and its event in another delivery beside a
    // new one: each event is one row.
    assert_eq!(guild.sent(&ours(), &body).await, Accepted);
    let more = batch(&[offered("evt_1"), offered("evt_3")]);
    assert_eq!(guild.sent(&ours(), &more).await, Accepted);
    let ids: Vec<String> = guild.rows().into_iter().map(|row| row.event_id).collect();
    assert_eq!(ids, ["evt_1", "evt_3"]);
    assert_eq!(guild.asked(), 3);

    // A batch with nothing to keep is accepted without a write.
    for nothing in [
        batch(&[]),
        batch(&[json!({"id": "evt_9", "type": "ask.created"})]),
    ] {
        assert_eq!(guild.sent(&ours(), &nothing).await, Accepted);
    }
    assert_eq!(guild.asked(), 3);
}

#[tokio::test]
async fn nothing_is_read_or_stored_before_the_signature_holds() {
    let guild = Guild::new();
    let body = batch(&[offered("evt_1")]);
    let at = NOW.to_string();
    let good = signed(&ours(), DELIVERY, &at, &body);

    // A header missing, or sent twice, is not a delivery at all, and the
    // secrets are not even read for it.
    let whole = headers(DELIVERY, &at, &good);
    for missing in 0..3 {
        let mut partial = whole.to_vec();
        partial.remove(missing);
        assert_eq!(guild.given(&partial, &body).await, Malformed, "{missing}");
        let mut doubled = whole.to_vec();
        doubled.push(whole[missing]);
        assert_eq!(guild.given(&doubled, &body).await, Malformed, "{missing}");
    }
    assert_eq!(guild.given(&[], &body).await, Malformed);
    assert_eq!(guild.keys_read.load(Ordering::SeqCst), 0);

    // Signed by somebody else, over another id, another time or another
    // body: refused, whatever the body says.
    let other = signed(&theirs(), DELIVERY, &at, &body);
    let moved = signed(&ours(), "dlv_other", &at, &body);
    let earlier = signed(&ours(), DELIVERY, "1797926399", &body);
    let changed = signed(&ours(), DELIVERY, &at, b"[]");
    let wrong = [
        other.as_str(),
        &moved,
        &earlier,
        &changed,
        "",
        "v1,",
        "v2,AAAA",
    ];
    for (case, wrong) in wrong.into_iter().enumerate() {
        let refused = guild.given(&headers(DELIVERY, &at, wrong), &body).await;
        assert_eq!(refused, Unauthentic, "case {case}");
    }
    // The bytes that were signed are the bytes that arrived: the same
    // events written with other spacing are another body.
    let spaced = String::from_utf8(body.clone()).unwrap().replace(',', ", ");
    let refused = guild.given(&whole, spaced.as_bytes()).await;
    assert_eq!(refused, Unauthentic);
    // Not JSON at all is refused the same way while it is unsigned.
    let refused = guild.given(&headers(DELIVERY, &at, &other), b"{").await;
    assert_eq!(refused, Unauthentic);
    assert_eq!((guild.asked(), guild.rows().len()), (0, 0));

    assert_eq!(guild.given(&whole, &body).await, Accepted);
    assert_eq!(guild.rows().len(), 1);
}

#[tokio::test]
async fn a_delivery_counts_for_five_minutes_either_side_of_its_timestamp() {
    let guild = Guild::new();
    let body = batch(&[offered("evt_1")]);
    for (timestamp, outcome) in [
        (NOW - 301, Unauthentic),
        (NOW + 301, Unauthentic),
        (0, Unauthentic),
        (NOW - 300, Accepted),
        (NOW + 300, Accepted),
    ] {
        let at = timestamp.to_string();
        let good = signed(&ours(), DELIVERY, &at, &body);
        let answer = guild.given(&headers(DELIVERY, &at, &good), &body).await;
        assert_eq!(answer, outcome, "{timestamp}");
    }
    // A timestamp that is not a whole number of seconds is not one, even
    // signed as it stands.
    for at in ["1797926400.5", "now", "+1797926400", " 1797926400", ""] {
        let good = signed(&ours(), DELIVERY, at, &body);
        let answer = guild.given(&headers(DELIVERY, at, &good), &body).await;
        assert_eq!(answer, Malformed, "{at:?}");
    }
    assert_eq!(guild.asked(), 2);
}

#[tokio::test]
async fn a_signed_body_that_is_not_a_batch_is_refused_as_unreadable() {
    let guild = Guild::new();
    for body in [
        &b"{}"[..],
        b"null",
        b"",
        b"[",
        b"{\"events\":[]}",
        b"\"[]\"",
    ] {
        assert_eq!(guild.sent(&ours(), body).await, Malformed, "{body:?}");
    }
    assert_eq!(guild.asked(), 0);
}

#[tokio::test]
async fn the_secrets_are_read_at_each_delivery() {
    let guild = Guild::new();
    let body = batch(&[offered("evt_1")]);
    assert_eq!(guild.sent(&theirs(), &body).await, Unauthentic);
    // While a secret is being replaced both count, whichever Guild used.
    *guild.secrets.lock().unwrap() = Some(format!("{} {}", theirs(), ours()));
    assert_eq!(guild.sent(&theirs(), &body).await, Accepted);
    assert_eq!(guild.sent(&ours(), &body).await, Accepted);
    // Then the old one is gone.
    *guild.secrets.lock().unwrap() = Some(theirs());
    assert_eq!(guild.sent(&ours(), &body).await, Unauthentic);
    assert_eq!(guild.sent(&theirs(), &body).await, Accepted);

    // Missing or damaged, nothing can be told apart: Guild is asked to
    // send it again, and nothing is stored meanwhile.
    let asked = guild.asked();
    for unreadable in [None, Some(String::new()), Some("whsec_!".to_owned())] {
        *guild.secrets.lock().unwrap() = unreadable;
        assert_eq!(guild.sent(&theirs(), &body).await, Unavailable);
    }
    assert_eq!(guild.asked(), asked);
    assert_eq!(guild.keys_read.load(Ordering::SeqCst), 8);
}

#[tokio::test(start_paused = true)]
async fn a_batch_that_cannot_be_stored_in_time_is_sent_again() {
    let guild = Guild::new();
    let body = batch(&[offered("evt_1"), offered("evt_2")]);
    guild.store.rows.fail(true);
    assert_eq!(guild.sent(&ours(), &body).await, Unavailable);
    assert_eq!(guild.rows().len(), 0);
    guild.store.rows.fail(false);

    // Slower than Guild waits: answered in time as not stored, whatever
    // becomes of the write.
    *guild.store.slow.lock().unwrap() = Some(STORE_BUDGET + Duration::from_secs(1));
    let began = tokio::time::Instant::now();
    assert_eq!(guild.sent(&ours(), &body).await, Unavailable);
    let waited = began.elapsed();
    let limit = STORE_BUDGET + Duration::from_secs(1);
    assert!((STORE_BUDGET..limit).contains(&waited), "{waited:?}");
    assert!(limit < Duration::from_secs(10));

    // Within the wait it is stored, and the same delivery is accepted.
    *guild.store.slow.lock().unwrap() = Some(STORE_BUDGET - Duration::from_secs(1));
    assert_eq!(guild.sent(&ours(), &body).await, Accepted);
    assert_eq!(guild.rows().len(), 2);
}
