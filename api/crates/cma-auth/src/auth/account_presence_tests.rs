use super::*;
use axum::{
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Router,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

type Seen = Arc<Mutex<Vec<(Option<String>, Value)>>>;

const PRESENT: AccountAnswer = AccountAnswer::PRESENT;
const ABSENT: AccountAnswer = AccountAnswer::ABSENT;
/// 2026-12-24T16:00:00Z in milliseconds since the Unix epoch.
const DISABLED_MS: i64 = 1_798_128_000_000;

/// A stand-in for the identity source on a local address. It answers every
/// question with `status` and `body` and keeps what it was sent.
struct Source {
    origin: String,
    seen: Seen,
}

async fn source(status: u16, body: impl Into<String>) -> Source {
    slow_source(status, body, Duration::ZERO).await
}

async fn slow_source(status: u16, body: impl Into<String>, delay: Duration) -> Source {
    let seen = Seen::default();
    let answer = (StatusCode::from_u16(status).unwrap(), body.into());
    let handler = move |State(seen): State<Seen>, headers: HeaderMap, sent: String| {
        let answer = answer.clone();
        async move {
            let authorization = headers.get(header::AUTHORIZATION);
            let authorization = authorization.and_then(|value| value.to_str().ok());
            let sent = serde_json::from_str(&sent).unwrap_or(Value::Null);
            let entry = (authorization.map(str::to_owned), sent);
            seen.lock().unwrap().push(entry);
            tokio::time::sleep(delay).await;
            let json = [(header::CONTENT_TYPE, "application/json")];
            (answer.0, json, answer.1).into_response()
        }
    };
    let router = Router::new()
        .route(CHECK_PATH, post(handler))
        .fallback(|| async { Response::builder().status(404).body(String::new()).unwrap() })
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    Source { origin, seen }
}

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

impl Source {
    fn client(&self) -> IdentityPresence {
        IdentityPresence::new(http(), &self.origin, "cma-test", "synthetic-client-value")
    }

    async fn asked(&self, people: &[&str]) -> Result<Vec<AccountAnswer>, AccountPresenceUnknown> {
        let subjects: Vec<_> = people.iter().map(|id| SubjectId::new(*id)).collect();
        self.client().present(&subjects).await
    }

    fn questions(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

fn people(answers: &[(&str, bool)]) -> String {
    let people: Vec<_> = answers
        .iter()
        .map(|(subject, active)| json!({"subject": subject, "active": active}))
        .collect();
    json!({"memberships": [], "people": people}).to_string()
}

#[tokio::test]
async fn one_question_names_everyone_and_is_answered_in_the_order_asked() {
    let answer = people(&[("person-a", true), ("person-b", false), ("person-a", true)]);
    let source = source(200, answer).await;
    let answered = source.asked(&["person-a", "person-b", "person-a"]).await;
    assert_eq!(answered, Ok(vec![PRESENT, ABSENT, PRESENT]));

    let seen = source.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    // The client's own credentials, and the documented question: no
    // membership checks, and the people by their ids.
    // "cma-test:synthetic-client-value" in Base64.
    let basic = "Basic Y21hLXRlc3Q6c3ludGhldGljLWNsaWVudC12YWx1ZQ==";
    assert_eq!(seen[0].0.as_deref(), Some(basic));
    let question = json!({"checks": [], "people": ["person-a", "person-b", "person-a"]});
    assert_eq!(seen[0].1, question);
}

#[tokio::test]
async fn an_answer_may_carry_more_than_this_service_reads() {
    let body = json!({"memberships": [], "people": [
        {"subject": "person-a", "active": false, "kind": "person"}], "as_of": 7});
    let source = source(200, body.to_string()).await;
    assert_eq!(source.asked(&["person-a"]).await, Ok(vec![ABSENT]));
}

/// One person, active, with `last_disabled_at` as given.
fn back(last_disabled_at: Value) -> String {
    json!({"memberships": [], "people": [
        {"subject": "person-a", "active": true, "last_disabled_at": last_disabled_at}]})
    .to_string()
}

#[tokio::test]
async fn when_a_person_was_last_disabled_is_read_as_an_instant() {
    // One instant, however it is written, to the millisecond.
    for written in [
        "2026-12-24T16:00:00Z",
        "2026-12-24T16:00:00.000Z",
        "2026-12-24T16:00:00.000000000Z",
        "2026-12-24T16:00:00+00:00",
        "2026-12-25T00:00:00+08:00",
        "2026-12-24T08:00:00.000-08:00",
        // The date and the time may be parted by a space.
        "2026-12-24 16:00:00Z",
        // Anything finer than a millisecond is dropped, never rounded up.
        "2026-12-24T16:00:00.000999Z",
    ] {
        let source = source(200, back(json!(written))).await;
        let answered = source.asked(&["person-a"]).await;
        let expected = AccountAnswer::back_since(DISABLED_MS);
        assert_eq!(answered, Ok(vec![expected]), "{written}");
    }
    // Another millisecond is another instant.
    for (written, ms) in [
        ("2026-12-24T16:00:00.001Z", DISABLED_MS + 1),
        ("2026-12-24T16:00:00.123456Z", DISABLED_MS + 123),
        ("2026-12-24T15:59:59.999Z", DISABLED_MS - 1),
    ] {
        let source = source(200, back(json!(written))).await;
        let answered = source.asked(&["person-a"]).await;
        assert_eq!(answered, Ok(vec![AccountAnswer::back_since(ms)]));
    }

    // No time named, in either way of saying so, is none.
    let source = self::source(200, back(Value::Null)).await;
    assert_eq!(source.asked(&["person-a"]).await, Ok(vec![PRESENT]));
    let source = self::source(200, people(&[("person-a", true)])).await;
    assert_eq!(source.asked(&["person-a"]).await, Ok(vec![PRESENT]));

    // The source names none for a person who cannot sign in. Whatever is
    // there is not looked at: they cannot sign in, and that is all.
    for written in [json!("2026-12-24T16:00:00Z"), json!("soon"), json!(7)] {
        let gone = json!({"people": [
            {"subject": "person-a", "active": false, "last_disabled_at": written}]});
        let source = self::source(200, gone.to_string()).await;
        assert_eq!(source.asked(&["person-a"]).await, Ok(vec![ABSENT]));
    }
}

#[tokio::test]
async fn a_time_that_cannot_be_read_leaves_the_whole_question_unanswered() {
    for written in [
        json!(""),
        json!("yesterday"),
        json!("2026-12-24"),
        json!("2026-12-24T16:00:00"),
        json!("2026-12-24 16:00"),
        json!("2026-13-24T16:00:00Z"),
        json!("1798128000"),
        json!(1_798_128_000_i64),
        json!(true),
        json!({"$date": "2026-12-24T16:00:00Z"}),
    ] {
        // Not for the person it was named for, and not for the one asked
        // about beside them. It is not read as "never disabled".
        let body = json!({"people": [
            {"subject": "person-a", "active": true, "last_disabled_at": written},
            {"subject": "person-b", "active": false}]});
        let source = source(200, body.to_string()).await;
        let answered = source.asked(&["person-a", "person-b"]).await;
        assert_eq!(answered, Err(AccountPresenceUnknown), "{written}");
    }
}

#[tokio::test]
async fn anything_short_of_a_complete_answer_is_no_answer() {
    let one = people(&[("person-a", false)]);
    let two = people(&[("person-a", false), ("person-b", false)]);
    let three = people(&[
        ("person-a", false),
        ("person-b", false),
        ("person-c", false),
    ]);
    let swapped = people(&[("person-b", false), ("person-a", false)]);
    let another = people(&[("person-a", false), ("person-x", false)]);
    let text = r#"{"people":[{"subject":"person-a","active":"false"},{"subject":"person-b","active":false}]}"#;
    let null = r#"{"people":[{"subject":"person-a","active":null},{"subject":"person-b","active":false}]}"#;
    let number =
        r#"{"people":[{"subject":"person-a","active":0},{"subject":"person-b","active":false}]}"#;
    let unnamed = r#"{"people":[{"active":false},{"active":false}]}"#;
    let bare = r#"{"people":[false,false]}"#;
    let huge = format!(
        r#"{{"people":[],"padding":"{}"}}"#,
        "x".repeat(MAX_ANSWER_BYTES)
    );
    let cases: Vec<(&str, u16, String)> = vec![
        // A version that does not know `people` refuses the request.
        ("unknown field", 400, r#"{"error":"bad_request"}"#.into()),
        (
            "wrong credentials",
            401,
            r#"{"error":"invalid_client"}"#.into(),
        ),
        ("not approved", 403, two.clone()),
        ("too many requests", 429, two.clone()),
        ("could not complete", 503, two.clone()),
        ("another success", 201, two.clone()),
        ("no content", 204, String::new()),
        ("moved", 302, two.clone()),
        ("no people", 200, r#"{"memberships":[]}"#.into()),
        (
            "people not a list",
            200,
            r#"{"people":{"person-a":false}}"#.into(),
        ),
        ("empty", 200, r#"{"people":[]}"#.into()),
        ("one short", 200, one),
        ("one over", 200, three),
        ("out of order", 200, swapped),
        ("another person", 200, another),
        ("answer as text", 200, text.into()),
        ("answer missing", 200, null.into()),
        ("answer as number", 200, number.into()),
        ("nobody named", 200, unnamed.into()),
        ("bare answers", 200, bare.into()),
        ("not json", 200, "active".into()),
        ("nothing", 200, String::new()),
        ("too large", 200, huge),
    ];
    for (name, status, body) in cases {
        let source = source(status, body).await;
        let answered = source.asked(&["person-a", "person-b"]).await;
        assert_eq!(answered, Err(AccountPresenceUnknown), "{name}");
        assert_eq!(source.questions(), 1, "{name}");
    }
}

#[tokio::test]
async fn a_source_that_does_not_answer_in_time_has_not_answered() {
    let answer = people(&[("person-a", true)]);
    let source = slow_source(200, answer, Duration::from_millis(400)).await;
    let mut client = source.client();
    client.budget = Duration::from_millis(50);
    let subject = [SubjectId::new("person-a")];
    assert_eq!(client.present(&subject).await, Err(AccountPresenceUnknown));

    // Nor has one that cannot be reached.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let client = IdentityPresence::new(http(), &origin, "cma-test", "synthetic-client-value");
    assert_eq!(client.present(&subject).await, Err(AccountPresenceUnknown));
}

#[tokio::test]
async fn a_question_the_source_would_refuse_is_not_sent() {
    let source = source(200, people(&[])).await;
    let long = "x".repeat(MAX_SUBJECT_BYTES + 1);
    let crowd: Vec<String> = (0..=MAX_PRESENCE_SUBJECTS)
        .map(|n| format!("person-{n}"))
        .collect();
    let crowd: Vec<&str> = crowd.iter().map(String::as_str).collect();
    for people in [&[][..], &[""], &["person-a", "  "], &[&long], &crowd] {
        assert_eq!(source.asked(people).await, Err(AccountPresenceUnknown));
    }
    assert_eq!(source.questions(), 0);

    // At the limits it is.
    let widest = "x".repeat(MAX_SUBJECT_BYTES);
    let full: Vec<(&str, bool)> = vec![(&widest, true); MAX_PRESENCE_SUBJECTS];
    let source = self::source(200, people(&full)).await;
    let asked = vec![widest.as_str(); MAX_PRESENCE_SUBJECTS];
    let answered = source.asked(&asked).await;
    assert_eq!(answered, Ok(vec![PRESENT; MAX_PRESENCE_SUBJECTS]));
}

#[tokio::test]
async fn the_check_goes_to_wherever_this_process_reaches_its_identity_source() {
    let source = source(200, people(&[("person-a", true)])).await;
    let provider = |base_url: &str| AuthMode::Provider {
        base_url: base_url.into(),
        client_id: "cma-test".into(),
        client_secret: "synthetic-client-value".into(),
        public_url: "https://cma.example".into(),
    };
    let subject = [SubjectId::new("person-a")];

    // The configured address, which may be a local one.
    let auth = AuthState::in_memory(
        crate::http_projection_fixture::PROJECTION,
        provider(&format!("{}/", source.origin)),
        None,
    );
    assert_eq!(auth.identity_origin(), Some(source.origin.as_str()));
    let client = auth.account_presence().unwrap();
    assert_eq!(client.present(&subject).await, Ok(vec![PRESENT]));

    // The in-cluster address when one is set.
    let auth = AuthState::in_memory(
        crate::http_projection_fixture::PROJECTION,
        provider("https://identity.example"),
        None,
    )
    .with_internal_base_url(Some(&source.origin));
    assert_eq!(auth.identity_origin(), Some(source.origin.as_str()));
    let client = auth.account_presence().unwrap();
    assert_eq!(client.present(&subject).await, Ok(vec![PRESENT]));
    assert_eq!(source.questions(), 2);

    // Signing people in without an identity source, there is nobody to ask.
    let local_mode = AuthMode::Trusted {
        subject: "local".into(),
    };
    let auth = AuthState::in_memory(crate::http_projection_fixture::PROJECTION, local_mode, None);
    assert!(auth.identity_origin().is_none() && auth.account_presence().is_none());
}
