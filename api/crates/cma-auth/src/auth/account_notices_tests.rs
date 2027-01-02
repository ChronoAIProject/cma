use super::*;
use layer2_core::account_presence::InMemoryAccountNoticeStore;
use DeliveryOutcome::{Accepted, Malformed, Unauthentic, Unavailable};

const SECRET: &str = "nyxid-identity-event-test-secret";
/// 2026-12-24T08:00:00Z.
const SIGNED_AT: u64 = 1_798_099_200;
const EVENT: &str = "0b9d6f3e-5a1c-4f7e-9d2b-6c8a1e4f7a90";
const PERSON: &str = "7c1e0c52-3c1d-4a7e-8f0a-2b9d5e6f1a23";
/// One delivery as documented, and its signature worked out by another
/// implementation of HMAC-SHA256 over `1798099200.` and these bytes.
const BODY: &str = r#"{"event_id":"0b9d6f3e-5a1c-4f7e-9d2b-6c8a1e4f7a90","occurred_at":"2026-12-24T08:00:00.250Z","event_type":"user.disabled","data":{"user_id":"7c1e0c52-3c1d-4a7e-8f0a-2b9d5e6f1a23"}}"#;
const TAG: &str = "f92ea9b7d40f39a7e8332d7a4a70887f38faa7ee9e814a06aaca7f02805d3c2c";

struct Receiver {
    intake: IdentityEventIntake,
    notices: Arc<InMemoryAccountNoticeStore>,
    recorded: Arc<Notify>,
}

fn receiver_at(now: u64, secret: Option<&'static str>) -> Receiver {
    let notices = Arc::new(InMemoryAccountNoticeStore::default());
    notices.set_now("2026-12-24T08:00:02Z");
    let recorded = Arc::new(Notify::new());
    let intake = IdentityEventIntake::new(
        move || secret.map(str::to_owned),
        notices.clone(),
        recorded.clone(),
    )
    .at(move || UNIX_EPOCH + Duration::from_secs(now));
    Receiver {
        intake,
        notices,
        recorded,
    }
}

fn receiver() -> Receiver {
    receiver_at(SIGNED_AT, Some(SECRET))
}

fn tag(secret: &str, timestamp: &str, body: &str) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let message = format!("{timestamp}.{body}");
    let tag = hmac::sign(&key, message.as_bytes());
    let hex: String = tag.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    format!("sha256={hex}")
}

fn headers(id: &str, timestamp: &str, signature: &str) -> Vec<(String, String)> {
    vec![
        ("content-type".to_owned(), "application/json".to_owned()),
        (DELIVERY_ID.to_owned(), id.to_owned()),
        (TIMESTAMP.to_owned(), timestamp.to_owned()),
        (SIGNATURE.to_owned(), signature.to_owned()),
    ]
}

impl Receiver {
    async fn given(&self, headers: &[(String, String)], body: &str) -> DeliveryOutcome {
        let body = body.as_bytes();
        self.intake.deliver(SignedDelivery { headers, body }).await
    }

    /// A delivery of `body` for event `id`, signed now with the secret.
    async fn sent(&self, id: &str, body: &str) -> DeliveryOutcome {
        let timestamp = SIGNED_AT.to_string();
        let headers = headers(id, &timestamp, &tag(SECRET, &timestamp, body));
        self.given(&headers, body).await
    }
}

fn event(id: &str, kind: &str, occurred_at: &str, data: serde_json::Value) -> String {
    serde_json::json!({"event_id": id, "occurred_at": occurred_at, "event_type": kind,
        "data": data})
    .to_string()
}

#[tokio::test]
async fn a_delivery_signed_as_documented_is_recorded_once_before_it_is_accepted() {
    // The helper signs exactly as the independent implementation did.
    let timestamp = SIGNED_AT.to_string();
    assert_eq!(tag(SECRET, &timestamp, BODY), format!("sha256={TAG}"));

    let receiver = receiver();
    let headers = headers(EVENT, &timestamp, &format!("sha256={TAG}"));
    assert_eq!(receiver.given(&headers, BODY).await, Accepted);
    let rows = receiver.notices.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].notice_id, EVENT);
    assert_eq!(rows[0].subject, Some(SubjectId::new(PERSON)));
    // The fraction of a second is dropped.
    assert_eq!(rows[0].disabled_at, "2026-12-24T08:00:00Z");
    // Whoever acts on notices is woken for a new one, and only then.
    receiver.recorded.notified().await;

    // Sent again with the same id and bytes, it is accepted and not
    // recorded a second time.
    assert_eq!(receiver.given(&headers, BODY).await, Accepted);
    assert_eq!(receiver.notices.rows().len(), 1);
    let woken = tokio::time::timeout(Duration::from_millis(20), receiver.recorded.notified());
    assert!(woken.await.is_err());
}

#[tokio::test]
async fn nothing_is_stored_for_a_delivery_that_is_not_shown_to_be_from_the_source() {
    let timestamp = SIGNED_AT.to_string();
    let good = format!("sha256={TAG}");
    let upper = format!("sha256={}", TAG.to_uppercase());
    let other = tag("another-secret", &timestamp, BODY);
    let stamped = tag(SECRET, "1798099201", BODY);
    let changed = BODY.replace("250", "251");
    let cases = [
        ("body changed", good.as_str(), changed.as_str()),
        ("other secret", other.as_str(), BODY),
        ("other timestamp", stamped.as_str(), BODY),
        ("no prefix", TAG, BODY),
        ("upper case", upper.as_str(), BODY),
        ("short", "sha256=f92e", BODY),
        ("empty", "", BODY),
    ];
    for (name, signature, body) in cases {
        let receiver = receiver();
        let sent = headers(EVENT, &timestamp, signature);
        assert_eq!(receiver.given(&sent, body).await, Unauthentic, "{name}");
        assert_eq!(receiver.notices.rows(), vec![], "{name}");
    }

    // A header that is missing, or sent twice, is no header.
    for dropped in [DELIVERY_ID, TIMESTAMP, SIGNATURE] {
        let receiver = receiver();
        let mut partial = headers(EVENT, &timestamp, &good);
        partial.retain(|(name, _)| name != dropped);
        assert_eq!(receiver.given(&partial, BODY).await, Unauthentic);
        let mut doubled = headers(EVENT, &timestamp, &good);
        let again = doubled.iter().find(|(name, _)| name == dropped).cloned();
        doubled.push(again.unwrap());
        assert_eq!(receiver.given(&doubled, BODY).await, Unauthentic);
        assert_eq!(receiver.notices.rows(), vec![]);
    }
}

#[tokio::test]
async fn a_delivery_counts_for_five_minutes_either_side_of_its_signing() {
    let timestamp = SIGNED_AT.to_string();
    let headers = headers(EVENT, &timestamp, &format!("sha256={TAG}"));
    for (now, outcome) in [
        (SIGNED_AT + 300, Accepted),
        (SIGNED_AT - 300, Accepted),
        (SIGNED_AT + 301, Unauthentic),
        (SIGNED_AT - 301, Unauthentic),
    ] {
        let receiver = receiver_at(now, Some(SECRET));
        assert_eq!(receiver.given(&headers, BODY).await, outcome, "{now}");
        let stored = usize::from(outcome == Accepted);
        assert_eq!(receiver.notices.rows().len(), stored, "{now}");
    }
}

#[tokio::test]
async fn a_signed_delivery_that_cannot_be_read_is_refused_and_not_stored() {
    let person = serde_json::json!({"user_id": PERSON});
    let now = "2026-12-24T08:00:00Z";
    let other = "11111111-2222-4333-8444-555555555555";
    let long = "x".repeat(129);
    let cases = [
        ("not json", EVENT, "{".to_owned()),
        ("an array", EVENT, format!("[{BODY}]")),
        (
            "no type",
            EVENT,
            format!(r#"{{"event_id":"{EVENT}","occurred_at":"{now}"}}"#),
        ),
        ("another id", other, BODY.to_owned()),
        (
            "id not a uuid",
            "event-1",
            event("event-1", DISABLED, now, person.clone()),
        ),
        (
            "no person",
            EVENT,
            event(EVENT, DISABLED, now, serde_json::json!({})),
        ),
        (
            "empty person",
            EVENT,
            event(EVENT, DISABLED, now, serde_json::json!({"user_id": ""})),
        ),
        (
            "long person",
            EVENT,
            event(EVENT, DISABLED, now, serde_json::json!({"user_id": long})),
        ),
        (
            "person not text",
            EVENT,
            event(EVENT, DISABLED, now, serde_json::json!({"user_id": 7})),
        ),
        (
            "no time",
            EVENT,
            event(EVENT, DISABLED, "yesterday", person.clone()),
        ),
    ];
    for (name, id, body) in cases {
        let receiver = receiver();
        assert_eq!(receiver.sent(id, &body).await, Malformed, "{name}");
        assert_eq!(receiver.notices.rows(), vec![], "{name}");
    }

    // A timestamp that is not a whole number of seconds, signed as sent.
    for timestamp in ["1798099200.5", "+1798099200", " 1798099200", ""] {
        let receiver = receiver();
        let headers = headers(EVENT, timestamp, &tag(SECRET, timestamp, BODY));
        assert_eq!(
            receiver.given(&headers, BODY).await,
            Malformed,
            "{timestamp}"
        );
        assert_eq!(receiver.notices.rows(), vec![]);
    }
}

#[tokio::test]
async fn every_other_kind_of_event_is_acknowledged_and_dropped() {
    let now = "2026-12-24T08:00:00Z";
    let data = serde_json::json!({"user_id": PERSON, "session_id": "s-1", "more": [1, 2]});
    for kind in [
        "session.revoked",
        "user.tokens_revoked",
        "oauth_consent.revoked",
        "agent_key.revoked",
        "agent_key.rotated",
        "organization_member.removed",
        "organization_member.role_changed",
        "organization.deleted",
        "signing_keys.changed",
        "user.enabled",
        "something.new",
    ] {
        let receiver = receiver();
        let body = event(EVENT, kind, now, data.clone());
        assert_eq!(receiver.sent(EVENT, &body).await, Accepted, "{kind}");
        assert_eq!(receiver.notices.rows(), vec![], "{kind}");
    }
    // Not even its time has to be readable.
    let receiver = receiver();
    let body = event(EVENT, "session.revoked", "", serde_json::Value::Null);
    assert_eq!(receiver.sent(EVENT, &body).await, Accepted);
}

#[tokio::test]
async fn a_disable_notice_carries_its_person_and_its_moment_in_utc() {
    let receiver = receiver();
    // Fields this service does not know are passed over.
    let body = serde_json::json!({"event_id": EVENT, "occurred_at": "2026-12-24T16:00:07.9+08:00",
        "event_type": DISABLED, "data": {"user_id": "person-a", "reason": "admin"},
        "attempt": 3})
    .to_string();
    assert_eq!(receiver.sent(EVENT, &body).await, Accepted);
    let row = &receiver.notices.rows()[0];
    assert_eq!(row.subject, Some(SubjectId::new("person-a")));
    assert_eq!(row.disabled_at, "2026-12-24T08:00:07Z");
    assert_eq!(row.received_at, "2026-12-24T08:00:02Z");
}

#[tokio::test]
async fn a_notice_that_could_not_be_stored_is_to_be_sent_again() {
    let receiver = receiver();
    receiver.notices.fail(true);
    assert_eq!(receiver.sent(EVENT, BODY).await, Unavailable);
    receiver.notices.fail(false);
    assert_eq!(receiver.notices.rows(), vec![]);
    assert_eq!(receiver.sent(EVENT, BODY).await, Accepted);
    assert_eq!(receiver.notices.rows().len(), 1);

    // Without its secret the receiver can judge nothing. It neither
    // accepts nor refuses for good.
    for secret in [None, Some("")] {
        let receiver = receiver_at(SIGNED_AT, secret);
        assert_eq!(receiver.sent(EVENT, BODY).await, Unavailable);
        assert_eq!(receiver.notices.rows(), vec![]);
    }
}

#[tokio::test]
async fn narrowing_app_consent_neither_records_account_disablement_nor_wakes_the_worker() {
    let receiver = receiver();
    let narrowed = event(
        EVENT,
        "oauth_consent.revoked",
        "2026-12-24T08:00:00Z",
        serde_json::json!({"user_id":PERSON, "client_id":"client", "allow_all_services":false,
            "allowed_service_ids":["selected"]}),
    );
    for _ in 0..2 {
        assert_eq!(receiver.sent(EVENT, &narrowed).await, Accepted);
        assert!(receiver.notices.rows().is_empty());
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(20), receiver.recorded.notified())
            .await
            .is_err()
    );

    // The independent disable event still reaches the same worker.
    let disabled = "f0b36161-fee3-4510-a6a9-cd937979b262";
    let body = event(
        disabled,
        "user.disabled",
        "2026-12-24T08:00:01Z",
        serde_json::json!({"user_id":PERSON}),
    );
    assert_eq!(receiver.sent(disabled, &body).await, Accepted);
    assert_eq!(receiver.notices.rows().len(), 1);
    assert_eq!(receiver.notices.rows()[0].notice_id, disabled);
    tokio::time::timeout(Duration::from_secs(1), receiver.recorded.notified())
        .await
        .unwrap();
}

#[derive(Default)]
struct CreditHints(std::sync::Mutex<Vec<CreditStandingHint>>);

#[async_trait]
impl CreditHintSink for CreditHints {
    async fn record_hint(&self, hint: CreditStandingHint) -> Result<(), CreditHintUnavailable> {
        self.0.lock().unwrap().push(hint);
        Ok(())
    }
}

#[test]
fn installing_credit_hints_preserves_the_exact_selected_sinks() {
    let fixture = receiver();
    let guild: Arc<dyn AccountNoticeStore> = fixture.notices.clone();
    let credit: Arc<dyn CreditHintSink> = Arc::new(CreditHints::default());
    let installed =
        fixture
            .intake
            .with_credit_hints(credit.clone(), "original-service".into(), true);
    assert!(Arc::ptr_eq(installed.notices.as_ref().unwrap(), &guild));
    let route = installed.credit_hints.as_ref().unwrap();
    assert!(Arc::ptr_eq(&route.sink, &credit));
    assert_eq!(route.service_id, "original-service");

    let disabled = installed.with_credit_hints(credit, "disabled-service".into(), false);
    assert!(disabled.notices.is_none());
    let replacement: Arc<dyn CreditHintSink> = Arc::new(CreditHints::default());
    let absent =
        disabled.with_credit_hints(replacement.clone(), "replacement-service".into(), true);
    assert!(absent.notices.is_none());
    let route = absent.credit_hints.as_ref().unwrap();
    assert!(Arc::ptr_eq(&route.sink, &replacement));
    assert_eq!(route.service_id, "replacement-service");
}

#[tokio::test]
async fn signed_cma_credit_hint_has_a_separate_sink_when_guild_notices_are_off() {
    let mut receiver = receiver();
    let sink = Arc::new(CreditHints::default());
    receiver.intake =
        receiver
            .intake
            .with_credit_hints(sink.clone(), "fixture-billing-id".into(), false);
    let payload = |service| {
        event(
            EVENT,
            "billing.standing_changed",
            "2026-12-24T08:00:00Z",
            serde_json::json!({"user_id": PERSON, "service_id": service, "standing_revision": "27"}),
        )
    };

    for wrong_service in ["cma", "Fixture-billing-id"] {
        assert_eq!(
            receiver.sent(EVENT, &payload(wrong_service)).await,
            Malformed
        );
    }
    assert_eq!(receiver.sent(EVENT, BODY).await, Accepted);
    assert!(receiver.notices.rows().is_empty());
    assert!(sink.0.lock().unwrap().is_empty());
    assert_eq!(
        receiver.sent(EVENT, &payload("fixture-billing-id")).await,
        Accepted
    );
    assert_eq!(
        *sink.0.lock().unwrap(),
        vec![CreditStandingHint {
            id: EVENT.into(),
            owner: SubjectId::new(PERSON),
            revision: 27,
            restricted_since_revision: None,
        }],
    );
}

struct HeldCreditWrite {
    first:
        std::sync::Mutex<Option<tokio::sync::oneshot::Receiver<Result<(), CreditHintUnavailable>>>>,
    saved: CreditHints,
}

#[async_trait]
impl CreditHintSink for HeldCreditWrite {
    async fn record_hint(&self, hint: CreditStandingHint) -> Result<(), CreditHintUnavailable> {
        let first = self.first.lock().unwrap().take();
        if let Some(first) = first {
            first.await.expect("fixture supplies the write result")?;
        }
        self.saved.record_hint(hint).await
    }
}

#[tokio::test]
async fn credit_hint_acknowledgement_waits_for_the_write_and_retries_the_same_delivery() {
    let mut receiver = receiver();
    let (write_result, held) = tokio::sync::oneshot::channel();
    let sink = Arc::new(HeldCreditWrite {
        first: std::sync::Mutex::new(Some(held)),
        saved: CreditHints::default(),
    });
    receiver.intake =
        receiver
            .intake
            .with_credit_hints(sink.clone(), "fixture-billing-id".into(), false);
    let body = event(
        EVENT,
        "billing.standing_changed",
        "2026-12-24T08:00:00Z",
        serde_json::json!({
            "user_id": PERSON, "service_id": "fixture-billing-id", "standing_revision": "41",
            "restricted_since_revision": "39"
        }),
    );

    let mut delivery = std::pin::pin!(receiver.sent(EVENT, &body));
    assert!(futures_util::poll!(delivery.as_mut()).is_pending());
    assert!(sink.first.lock().unwrap().is_none());
    assert!(sink.saved.0.lock().unwrap().is_empty());
    write_result.send(Err(CreditHintUnavailable)).unwrap();
    assert_eq!(delivery.await, Unavailable);
    assert!(sink.saved.0.lock().unwrap().is_empty());

    assert_eq!(receiver.sent(EVENT, &body).await, Accepted);
    assert_eq!(
        *sink.saved.0.lock().unwrap(),
        vec![CreditStandingHint {
            id: EVENT.into(),
            owner: SubjectId::new(PERSON),
            revision: 41,
            restricted_since_revision: Some(39),
        }]
    );
    assert!(receiver.notices.rows().is_empty());
}

#[tokio::test]
async fn credit_hint_revision_accepts_only_positive_signed_integers_in_either_wire_form() {
    use serde_json::json;

    let mut receiver = receiver();
    let sink = Arc::new(CreditHints::default());
    receiver.intake =
        receiver
            .intake
            .with_credit_hints(sink.clone(), "fixture-billing-id".into(), false);
    let payload = |revision| {
        event(
            EVENT,
            "billing.standing_changed",
            "2026-12-24T08:00:00Z",
            json!({"user_id": PERSON, "service_id": "fixture-billing-id", "standing_revision": revision}),
        )
    };
    for revision in [
        json!(0),
        json!(-1),
        json!(1.0),
        json!(9_223_372_036_854_775_808_u64),
        json!("0"),
        json!("-1"),
        json!("+1"),
        json!("01"),
        json!("1 "),
        json!("9223372036854775808"),
        json!(null),
    ] {
        assert_eq!(
            receiver.sent(EVENT, &payload(revision.clone())).await,
            Malformed,
            "{revision}"
        );
    }
    assert!(sink.0.lock().unwrap().is_empty());

    for revision in [
        json!(1),
        json!("1"),
        json!(i64::MAX),
        json!("9223372036854775807"),
    ] {
        assert_eq!(receiver.sent(EVENT, &payload(revision)).await, Accepted);
    }
    let saved = sink.0.lock().unwrap();
    assert_eq!(
        saved.iter().map(|hint| hint.revision).collect::<Vec<_>>(),
        vec![1, 1, 9_223_372_036_854_775_807, 9_223_372_036_854_775_807]
    );
}
