use super::*;
use axum::{
    extract::State,
    http::{HeaderMap, Uri},
    response::IntoResponse,
    Json, Router,
};
use serde_json::{json, Value};
use std::sync::Mutex;

#[derive(Clone)]
struct FixtureState {
    calls: Arc<Mutex<Vec<(String, String)>>>,
    response: Arc<Mutex<(u16, Value)>>,
}
struct Fixture {
    state: FixtureState,
    client: RecordClient,
    task: tokio::task::JoinHandle<()>,
}
impl Fixture {
    async fn new() -> Self {
        let state = FixtureState {
            calls: Arc::default(),
            response: Arc::new(Mutex::new((
                200,
                json!({"blob":STANDARD.encode(b"fixture"),"version":1}),
            ))),
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = RecordClient::new(
            &format!("http://{}", listener.local_addr().unwrap()),
            "read-fixture",
        )
        .unwrap();
        let app = Router::new().fallback(read).with_state(state.clone());
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            state,
            client,
            task,
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn read(
    State(state): State<FixtureState>,
    uri: Uri,
    headers: HeaderMap,
) -> impl IntoResponse {
    state.calls.lock().unwrap().push((
        uri.path().into(),
        headers["authorization"].to_str().unwrap().into(),
    ));
    let (status, body) = state.response.lock().unwrap().clone();
    (StatusCode::from_u16(status).unwrap(), Json(body))
}

#[tokio::test]
async fn id_reads_are_fresh_and_bound_to_the_selected_record_namespace() {
    let f = Fixture::new().await;
    let id = uuid::Uuid::new_v4().to_string();
    let first = f.client.read_by_id(&id).unwrap();
    assert!(f.state.calls.lock().unwrap().is_empty());
    assert_eq!(
        first.await.unwrap(),
        RecordValue {
            blob: b"fixture".to_vec(),
            version: 1
        }
    );
    f.state.response.lock().unwrap().1["version"] = 2.into();
    assert_eq!(f.client.read_by_id(&id).unwrap().await.unwrap().version, 2);
    f.client
        .clone()
        .interactions()
        .read_by_id(&id)
        .unwrap()
        .await
        .unwrap();
    f.client
        .clone()
        .connections()
        .read_by_id(&id)
        .unwrap()
        .await
        .unwrap();
    let calls = f.state.calls.lock().unwrap();
    assert_eq!(calls.len(), 4);
    assert_eq!(calls[0].0, format!("{RECORD_PATH}/{id}"));
    assert_eq!(calls[1].0, calls[0].0);
    assert_eq!(
        calls[2].0,
        format!("/api/v1/gateway/interaction-records/{id}")
    );
    assert_eq!(
        calls[3].0,
        format!("/api/v1/gateway/connection-records/{id}")
    );
    assert!(calls
        .iter()
        .all(|(_, bearer)| bearer == "Bearer read-fixture"));
}

#[tokio::test]
async fn id_read_construction_rejects_noncanonical_ids_and_unsupported_transports() {
    let f = Fixture::new().await;
    let id = uuid::Uuid::new_v4().to_string();
    for invalid in [
        "../other".to_owned(),
        "not-a-uuid".into(),
        "https://other.example/record".into(),
        format!("A{}", &id[1..]),
        id.replace('-', ""),
        format!("{id}?query=1"),
        uuid::Uuid::nil().to_string(),
        "6f9c1f43-5a1e-1c43-9b0e-3f8f61d1c2a7".into(),
    ] {
        assert!(matches!(
            f.client.read_by_id(&invalid),
            Err(RecordError::Rejected(_))
        ));
    }
    for client in [
        f.client.clone().thread_fences(),
        f.client.clone().media_continuations(),
    ] {
        assert!(matches!(
            client.read_by_id(&id),
            Err(RecordError::Unavailable(_))
        ));
    }
    assert!(f.state.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn id_and_url_reads_share_status_blob_size_and_version_validation() {
    let f = Fixture::new().await;
    let id = uuid::Uuid::new_v4().to_string();
    let url = f.client.record_url(&id).unwrap();
    for (status, body) in [
        (404, json!({})),
        (403, json!({})),
        (503, json!({})),
        (200, json!({"blob":"not base64","version":1})),
        (200, json!({"blob":"","version":1})),
        (
            200,
            json!({"blob":STANDARD.encode(vec![0;65_537]),"version":1}),
        ),
        (200, json!({"blob":STANDARD.encode(b"fixture")})),
    ] {
        *f.state.response.lock().unwrap() = (status, body);
        let by_id = f.client.read_by_id(&id).unwrap().await.unwrap_err();
        let by_url = f.client.get(url.as_str()).await.unwrap_err();
        assert_eq!(by_id, by_url);
    }
    assert_eq!(f.state.calls.lock().unwrap().len(), 14);
}

#[test]
fn record_blobs_borrow_plain_json_and_still_decode_escaped_json() {
    for (wire, borrowed) in [
        (br#"{"blob":"Zml4dHVyZQ==","version":1}"#.as_slice(), true),
        (
            br#"{"blob":"\u005aml4dHVyZQ==","version":1}"#.as_slice(),
            false,
        ),
    ] {
        let body: GetResponse<'_> = decode_json(wire).ok().unwrap();
        assert_eq!(matches!(body.blob, std::borrow::Cow::Borrowed(_)), borrowed);
        assert_eq!(STANDARD.decode(body.blob.as_bytes()).unwrap(), b"fixture");
        assert_eq!(body.version, 1);
    }
}

#[test]
fn record_url_matches_the_retained_parser_and_join_contract() {
    for origin in [
        "https://example.com",
        "http://127.0.0.1:8080/",
        "http://[::1]:8080",
        "https://例子.example",
    ] {
        let base = RecordClient::new(origin, "url-fixture").unwrap();
        for client in [
            base.clone(),
            base.clone().interactions(),
            base.connections(),
        ] {
            let id = uuid::Uuid::new_v4().to_string();
            let mut candidates = vec![
                id.clone(),
                id.to_uppercase(),
                id.replace('-', ""),
                format!("urn:uuid:{id}"),
                format!("{{{id}}}"),
                format!("{id}/"),
                format!("{id}?x"),
                format!("{id}#x"),
                String::new(),
                "界".into(),
            ];
            for position in 0..id.len() {
                for byte in b"0123456789abcdefABCDEF-%" {
                    let mut value = id.as_bytes().to_vec();
                    value[position] = *byte;
                    candidates.push(String::from_utf8(value).unwrap());
                }
            }
            for id in candidates {
                let expected = uuid::Uuid::parse_str(&id)
                    .ok()
                    .filter(|parsed| parsed.get_version_num() == 4 && parsed.to_string() == id);
                let actual = client.record_url(&id);
                assert_eq!(actual.is_ok(), expected.is_some(), "{id}");
                if let Ok(actual) = actual {
                    assert_eq!(
                        actual,
                        client
                            .base_url
                            .join(&format!("{}/{id}", client.record_path))
                            .unwrap()
                    );
                }
            }
        }
    }
}
