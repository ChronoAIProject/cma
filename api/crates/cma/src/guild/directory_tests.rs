use super::*;
use crate::producer_token::{ProducerToken, ProducerTokenError};
use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, HeaderValue, Method as Asked, Uri},
    response::{IntoResponse, Response},
    routing::any,
    Router,
};
use cma_trigger::guild_shares::work::GuildAvailability;
use layer2_core::SubjectId;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
};

const RUNTIME: &str = "rtm_01kd2yq6v8w3x5z7a9b1c2d3e9";
const WORKSPACE: &str = "gws_alpha";
const SHARE: &str = "gsh_0123456789abcdef0123456789abcdef";
const GUILD_AGENT: &str = "agt_01kd2yq6v8w3x5z7a9b1c2d3e9";
const JSON: &str = "application/json";

/// What a server in Guild's place is to answer next.
#[derive(Clone)]
struct Reply {
    status: u16,
    labelled: Option<&'static str>,
    wait: Option<String>,
    body: String,
    /// Says nothing for this long first.
    delay: Duration,
}

fn reply(status: u16, labelled: Option<&'static str>, body: impl ToString) -> Reply {
    Reply {
        status,
        labelled,
        wait: None,
        body: body.to_string(),
        delay: Duration::ZERO,
    }
}

/// A refusal as Guild writes one.
fn refused(status: u16, code: &str, more: Value) -> Reply {
    let mut said = json!({
        "type": format!("https://guild.example/problems/{code}"),
        "title": "Refused",
        "status": status,
        "detail": "private detail of the refusal",
        "code": code,
        "request_id": "req_synthetic_1",
    });
    said.as_object_mut()
        .unwrap()
        .extend(more.as_object().cloned().unwrap_or_default());
    reply(status, Some(PROBLEM), said)
}

/// What Guild's `v1.0.0-draft.9` adds to its refusal of a change in a
/// workspace that is stopped.
fn stopped_both_ways() -> Value {
    json!({"conflict": {"stopped": true}, "current": "stopped"})
}

fn listed() -> Reply {
    reply(
        200,
        Some(JSON),
        json!({"id": GUILD_AGENT, "state": "paused"}),
    )
}

struct Heard {
    method: Asked,
    address: String,
    headers: HeaderMap,
    body: String,
}

#[derive(Default)]
struct Script {
    replies: Mutex<VecDeque<Reply>>,
    heard: Mutex<Vec<Heard>>,
}

async fn answer(
    State(script): State<Arc<Script>>,
    method: Asked,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let missing_actor = uri.path() == format!("/guild/v1/workspaces/{WORKSPACE}")
        && !headers.contains_key("acting-as");
    script.heard.lock().unwrap().push(Heard {
        method,
        address: uri.to_string(),
        headers,
        body: String::from_utf8(body.to_vec()).unwrap(),
    });
    let next = script.replies.lock().unwrap().pop_front();
    let next = next.expect("a call nobody expected");
    let next = if missing_actor {
        refused(404, "not_found", json!({}))
    } else {
        next
    };
    tokio::time::sleep(next.delay).await;
    let mut response = (
        StatusCode::from_u16(next.status).unwrap(),
        next.body.clone(),
    )
        .into_response();
    let headers = response.headers_mut();
    headers.remove(header::CONTENT_TYPE);
    if let Some(labelled) = next.labelled {
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(labelled));
    }
    if let Some(wait) = &next.wait {
        headers.insert(header::RETRY_AFTER, wait.parse().unwrap());
    }
    if next.status == 302 {
        // Back to this server, where one more call would be counted.
        headers.insert(header::LOCATION, HeaderValue::from_static("/elsewhere"));
    }
    response
}

/// Tokens that count how often they were asked for.
#[derive(Default)]
struct Tokens {
    given: AtomicUsize,
    /// Set, no token is to be had.
    failing: Mutex<Option<ProducerTokenError>>,
}

#[async_trait::async_trait]
impl ProducerTokenProvider for Tokens {
    async fn token(&self) -> Result<ProducerToken, ProducerTokenError> {
        if let Some(error) = self.failing.lock().unwrap().clone() {
            return Err(error);
        }
        let given = self.given.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(ProducerToken::new(format!("synthetic-token-{given}")))
    }

    async fn rejected(
        &self,
        _: &ProducerToken,
    ) -> Result<Option<ProducerToken>, ProducerTokenError> {
        self.token().await.map(Some)
    }
}

/// A server that answers every call with the next of `replies`, and
/// keeps what it was sent.
async fn serve(
    replies: Vec<Reply>,
) -> (
    Arc<Script>,
    std::net::SocketAddr,
    tokio::task::JoinHandle<()>,
) {
    let script = Arc::new(Script {
        replies: Mutex::new(replies.into()),
        heard: Mutex::default(),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new()
        .fallback(any(answer))
        .with_state(script.clone());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (script, address, task)
}

/// A server in Guild's place under a path of its own, and this service's
/// client for it.
struct Guild {
    script: Arc<Script>,
    tokens: Arc<Tokens>,
    client: Arc<GuildAgentDirectory>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Guild {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Guild {
    async fn answering(replies: Vec<Reply>) -> Self {
        Self::within(replies, Duration::from_secs(5)).await
    }

    async fn within(replies: Vec<Reply>, within: Duration) -> Self {
        let (script, address, task) = serve(replies).await;
        let base = format!("http://{address}/guild/").parse().unwrap();
        let tokens = Arc::new(Tokens::default());
        let client =
            GuildAgentDirectory::build(base, RUNTIME.into(), tokens.clone(), within, false);
        Self {
            script,
            tokens,
            client: Arc::new(client.unwrap()),
            task,
        }
    }

    fn calls(&self) -> usize {
        self.script.heard.lock().unwrap().len()
    }

    async fn list(&self) -> GuildListingAnswer {
        self.client.list(&listing()).await
    }

    async fn withdraw(&self) -> GuildWithdrawalAnswer {
        self.client
            .withdraw(WORKSPACE, &GuildShareId(SHARE.into()))
            .await
    }
}

/// A server in Guild's place for tests elsewhere in this crate. It knows
/// this service, lists the one share it is asked to, and keeps what it
/// was sent.
pub(crate) struct ListingGuild(Guild);

impl ListingGuild {
    pub(crate) async fn new() -> Self {
        let known = reply(200, Some(JSON), json!({"items": []}));
        Self(Guild::answering(vec![known, listed()]).await)
    }

    pub(crate) fn client(&self) -> Arc<GuildAgentDirectory> {
        self.0.client.clone()
    }

    /// What it was asked to list, as it was sent.
    pub(crate) fn listings(&self) -> Vec<Value> {
        let heard = self.0.script.heard.lock().unwrap();
        let listings = heard.iter().filter(|call| call.method == Asked::PUT);
        let listings = listings.map(|call| serde_json::from_str(&call.body).unwrap());
        listings.collect()
    }
}

fn listing() -> GuildListing {
    GuildListing {
        share_id: GuildShareId(SHARE.into()),
        guild_workspace_id: WORKSPACE.into(),
        owner: SubjectId::new("owner-a"),
        name: "Private name of the Agent".into(),
        availability: GuildAvailability::Paused,
        values: false,
    }
}

fn agent_address() -> String {
    format!("/guild/v1/workspaces/{WORKSPACE}/runtimes/{RUNTIME}/agents/{SHARE}")
}

#[tokio::test]
async fn a_share_is_listed_as_guild_writes_it_and_its_agent_id_is_kept() {
    let guild = Guild::answering(vec![listed()]).await;
    let answer = guild.list().await;
    let agent_ref = GUILD_AGENT.to_owned();
    assert_eq!(answer, GuildListingAnswer::Listed { agent_ref });

    let heard = guild.script.heard.lock().unwrap();
    let call = &heard[0];
    assert_eq!(heard.len(), 1);
    // Under the path the deployment's Guild is at.
    assert_eq!(
        (&call.method, call.address.as_str()),
        (&Asked::PUT, agent_address().as_str())
    );
    assert_eq!(call.headers["authorization"], "Bearer synthetic-token-1");
    assert_eq!(call.headers["content-type"], JSON);
    assert_eq!(call.headers["user-agent"], "CMA-Guild/1");
    assert!(!call.headers.contains_key("cookie"));
    // The five things Guild is told and nothing else. Never as open to work.
    let body: Value = serde_json::from_str(&call.body).unwrap();
    let expected = json!({
        "name": "Private name of the Agent",
        "owner": {"type": "person", "id": "owner-a"},
        "access": "owner",
        "state": "paused",
        "max_concurrent_runs": 1,
    });
    assert_eq!(body, expected);
}

#[tokio::test]
async fn each_refusal_of_guilds_is_told_apart() {
    let member = json!({"errors": [{"field": "/owner/id", "message": "is not an active member"}]});
    let name = json!({"errors": [{"field": "/name", "message": "is too long"}]});
    for (said, expected) in [
        (
            refused(409, "invalid_state", json!({"current": "stopped"})),
            GuildListingRefusal::WorkspaceStopped,
        ),
        // The same as Guild says it since `v1.0.0-draft.9`: beside the
        // older word for a time, and then alone.
        (
            refused(409, "invalid_state", stopped_both_ways()),
            GuildListingRefusal::WorkspaceStopped,
        ),
        (
            refused(409, "invalid_state", json!({"conflict": {"stopped": true}})),
            GuildListingRefusal::WorkspaceStopped,
        ),
        // Where the newer says nothing of a stop, the older is read.
        (
            refused(
                409,
                "invalid_state",
                json!({"conflict": null, "current": "stopped"}),
            ),
            GuildListingRefusal::WorkspaceStopped,
        ),
        (
            refused(
                409,
                "limit_reached",
                json!({"limit": "agents_per_workspace"}),
            ),
            GuildListingRefusal::WorkspaceFull,
        ),
        (
            refused(400, "invalid_request", member),
            GuildListingRefusal::OwnerNotMember,
        ),
        (
            refused(403, "forbidden", json!({})),
            GuildListingRefusal::NotPermitted,
        ),
        (
            refused(404, "not_found", json!({})),
            GuildListingRefusal::NotConnected,
        ),
        // Refusals that are not one of those are not taken for one.
        (
            refused(409, "invalid_state", json!({"current": "erasing"})),
            GuildListingRefusal::Other,
        ),
        (
            refused(409, "invalid_state", json!({})),
            GuildListingRefusal::Other,
        ),
        (
            refused(
                409,
                "invalid_state",
                json!({"conflict": {"status": "erasing"}, "current": "erasing"}),
            ),
            GuildListingRefusal::Other,
        ),
        // The newer says that the workspace is not stopped, and is the
        // one believed.
        (
            refused(
                409,
                "invalid_state",
                json!({"conflict": {"stopped": false}, "current": "stopped"}),
            ),
            GuildListingRefusal::Other,
        ),
        // What is not Guild's way of saying it says nothing.
        (
            refused(
                409,
                "invalid_state",
                json!({"conflict": {"stopped": "true"}}),
            ),
            GuildListingRefusal::Other,
        ),
        (
            refused(409, "invalid_state", json!({"conflict": "stopped"})),
            GuildListingRefusal::Other,
        ),
        // A stop is a reason only with the code Guild gives it under.
        (
            refused(409, "revision_mismatch", stopped_both_ways()),
            GuildListingRefusal::Other,
        ),
        (
            refused(409, "limit_reached", json!({"limit": "runs_per_period"})),
            GuildListingRefusal::Other,
        ),
        (
            refused(409, "limit_reached", json!({"limit": null})),
            GuildListingRefusal::Other,
        ),
        (
            refused(400, "invalid_request", name),
            GuildListingRefusal::Other,
        ),
        (
            refused(413, "payload_too_large", json!({})),
            GuildListingRefusal::Other,
        ),
        (
            refused(409, "a_code_from_later", json!({"run_ended": true})),
            GuildListingRefusal::Other,
        ),
    ] {
        let guild = Guild::answering(vec![said]).await;
        assert_eq!(guild.list().await, GuildListingAnswer::Refused(expected));
        // Asked once: nothing here is tried again at once.
        assert_eq!(guild.calls(), 1);
    }
}

#[tokio::test]
async fn an_answer_that_is_not_guilds_settles_nothing() {
    let waiting = |mut reply: Reply, wait: &str| {
        reply.wait = Some(wait.to_owned());
        reply
    };
    let later = httpdate::fmt_http_date(SystemTime::now() + Duration::from_secs(120));
    let long = json!({"id": "a".repeat(200)});
    let page = "<html>not found</html>";
    for (said, asked) in [
        // Told to wait, in seconds or until a time of day.
        (
            waiting(refused(429, "rate_limited", json!({})), "17"),
            Some(17..=17),
        ),
        (
            waiting(refused(429, "rate_limited", json!({})), &later),
            Some(110..=120),
        ),
        (
            waiting(refused(429, "rate_limited", json!({})), "86400"),
            Some(3600..=3600),
        ),
        (
            waiting(refused(429, "rate_limited", json!({})), "soon"),
            None,
        ),
        (refused(429, "rate_limited", json!({})), None),
        (waiting(reply(429, None, ""), "9"), Some(9..=9)),
        (
            waiting(refused(503, "unavailable", json!({})), "30"),
            Some(30..=30),
        ),
        (refused(503, "identity_unavailable", json!({})), None),
        (refused(500, "internal", json!({})), None),
        (
            reply(502, Some("text/html"), "<html>bad gateway</html>"),
            None,
        ),
        // What only looks like a refusal: a bare status from a wrong
        // address or from something in front of Guild.
        (reply(404, Some("text/html"), page), None),
        (reply(404, None, ""), None),
        (
            reply(404, Some(JSON), json!({"status": 404, "code": "not_found"})),
            None,
        ),
        (reply(403, Some("text/plain"), "forbidden"), None),
        (reply(409, Some(PROBLEM), "{"), None),
        // A refusal that says it is for another status than it came with.
        (
            reply(
                404,
                Some(PROBLEM),
                json!({"status": 403, "code": "not_found"}),
            ),
            None,
        ),
        (reply(404, Some(PROBLEM), json!({"status": 404})), None),
        // Done, and nothing in it that says which Agent.
        (reply(200, Some(JSON), "{}"), None),
        (reply(200, Some(JSON), json!({"id": 7})), None),
        (reply(200, Some(JSON), long), None),
        (reply(200, Some("text/html"), "<html>welcome</html>"), None),
        (reply(201, Some(JSON), json!({"id": GUILD_AGENT})), None),
        (reply(204, None, ""), None),
    ] {
        let status = said.status;
        let guild = Guild::answering(vec![said]).await;
        let GuildListingAnswer::Later(waited) = guild.list().await else {
            panic!("{status} settled something");
        };
        let waited = waited.map(|waited| waited.as_secs());
        match asked {
            Some(asked) => assert!(waited.is_some_and(|waited| asked.contains(&waited))),
            None => assert_eq!(waited, None, "{status}"),
        }
        assert_eq!(guild.calls(), 1);
    }
}

#[tokio::test]
async fn a_redirect_is_never_followed_and_silence_is_not_waited_out() {
    let guild = Guild::answering(vec![reply(302, None, ""), listed()]).await;
    assert_eq!(guild.list().await, GuildListingAnswer::Later(None));
    assert_eq!(guild.calls(), 1);

    let mut slow = listed();
    slow.delay = Duration::from_secs(2);
    let guild = Guild::within(vec![slow.clone(), slow], Duration::from_millis(200)).await;
    let asked = std::time::Instant::now();
    assert_eq!(guild.list().await, GuildListingAnswer::Later(None));
    assert!(asked.elapsed() < Duration::from_secs(1));
    assert_eq!(guild.withdraw().await, GuildWithdrawalAnswer::Later(None));

    // Port zero cannot be a bound service endpoint.
    let base = "http://127.0.0.1:0/";
    let tokens = Arc::new(Tokens::default());
    let within = Duration::from_secs(5);
    let client =
        GuildAgentDirectory::build(base.parse().unwrap(), RUNTIME.into(), tokens, within, false);
    let client = client.unwrap();
    assert_eq!(
        client.list(&listing()).await,
        GuildListingAnswer::Later(None)
    );
    assert_eq!(client.recognition().await, GuildRecognition::Unknown);
}

#[tokio::test]
async fn a_token_guild_turns_down_is_replaced_once() {
    let turned_down = || refused(401, "unauthenticated", json!({}));
    let guild = Guild::answering(vec![turned_down(), listed()]).await;
    assert!(matches!(
        guild.list().await,
        GuildListingAnswer::Listed { .. }
    ));
    {
        let heard = guild.script.heard.lock().unwrap();
        assert_eq!(heard.len(), 2);
        assert_eq!(
            heard[0].headers["authorization"],
            "Bearer synthetic-token-1"
        );
        assert_eq!(
            heard[1].headers["authorization"],
            "Bearer synthetic-token-2"
        );
        // The same request both times.
        assert_eq!(
            (&heard[0].method, &heard[0].address),
            (&heard[1].method, &heard[1].address)
        );
        assert_eq!(heard[0].body, heard[1].body);
    }

    // Turned down again, it is left for later: no third call.
    let guild = Guild::answering(vec![turned_down(), turned_down(), listed()]).await;
    assert_eq!(guild.list().await, GuildListingAnswer::Later(None));
    assert_eq!(guild.calls(), 2);
    let guild = Guild::answering(vec![reply(401, None, ""), reply(401, None, "")]).await;
    assert_eq!(guild.withdraw().await, GuildWithdrawalAnswer::Later(None));
    assert_eq!(guild.calls(), 2);

    // Without a token nothing is sent at all.
    for error in [
        ProducerTokenError::Retryable("synthetic".into()),
        ProducerTokenError::Invalid("synthetic".into()),
    ] {
        let guild = Guild::answering(vec![]).await;
        *guild.tokens.failing.lock().unwrap() = Some(error);
        assert_eq!(guild.list().await, GuildListingAnswer::Later(None));
        assert_eq!(guild.withdraw().await, GuildWithdrawalAnswer::Later(None));
        assert_eq!(guild.client.recognition().await, GuildRecognition::Unknown);
        assert_eq!(guild.calls(), 0);
    }
}

#[tokio::test]
async fn a_share_is_taken_back_by_its_ids_alone() {
    let guild = Guild::answering(vec![reply(204, None, "")]).await;
    assert_eq!(guild.withdraw().await, GuildWithdrawalAnswer::Withdrawn);
    {
        let heard = guild.script.heard.lock().unwrap();
        let call = &heard[0];
        assert_eq!(
            (&call.method, call.address.as_str()),
            (&Asked::DELETE, agent_address().as_str())
        );
        assert_eq!(call.headers["authorization"], "Bearer synthetic-token-1");
        assert!(call.body.is_empty() && !call.headers.contains_key("content-type"));
    }

    let stopped = json!({"current": "stopped"});
    for (said, expected) in [
        // Guild's own word that the workspace is not there for this
        // service, which is not what a wrong address says.
        (
            refused(404, "not_found", json!({})),
            GuildWithdrawalAnswer::NotConnected,
        ),
        (
            reply(404, Some("text/html"), "<html>"),
            GuildWithdrawalAnswer::Later(None),
        ),
        (reply(404, None, ""), GuildWithdrawalAnswer::Later(None)),
        (
            refused(403, "forbidden", json!({})),
            GuildWithdrawalAnswer::NotPermitted,
        ),
        (reply(403, None, ""), GuildWithdrawalAnswer::Later(None)),
        (
            refused(409, "invalid_state", stopped),
            GuildWithdrawalAnswer::Refused,
        ),
        (
            refused(400, "invalid_request", json!({})),
            GuildWithdrawalAnswer::Refused,
        ),
        (
            refused(500, "internal", json!({})),
            GuildWithdrawalAnswer::Later(None),
        ),
        (
            refused(429, "rate_limited", json!({})),
            GuildWithdrawalAnswer::Later(None),
        ),
        // Done is said one way only.
        (
            reply(200, Some(JSON), "{}"),
            GuildWithdrawalAnswer::Later(None),
        ),
    ] {
        let guild = Guild::answering(vec![said]).await;
        assert_eq!(guild.withdraw().await, expected);
        assert_eq!(guild.calls(), 1);
    }
}

#[tokio::test]
async fn guild_knows_this_service_only_when_it_lists_its_connections() {
    let page = json!({"items": [], "next_cursor": null});
    let guild = Guild::answering(vec![reply(200, Some(JSON), page)]).await;
    assert_eq!(
        guild.client.recognition().await,
        GuildRecognition::Recognised
    );
    {
        let heard = guild.script.heard.lock().unwrap();
        let expected = format!("/guild/v1/runtimes/{RUNTIME}/connections?limit=1");
        assert_eq!(
            (&heard[0].method, heard[0].address.as_str()),
            (&Asked::GET, expected.as_str())
        );
        assert_eq!(
            heard[0].headers["authorization"],
            "Bearer synthetic-token-1"
        );
    }
    let turned_down = || refused(401, "unauthenticated", json!({}));
    for (said, expected) in [
        // Another service's id, or one Guild has no service under.
        (
            vec![refused(404, "not_found", json!({}))],
            GuildRecognition::Unrecognised,
        ),
        (
            vec![refused(403, "forbidden", json!({}))],
            GuildRecognition::Unrecognised,
        ),
        (
            vec![turned_down(), turned_down()],
            GuildRecognition::Unrecognised,
        ),
        // Anything else says nothing either way.
        (
            vec![reply(404, Some("text/html"), "<html>")],
            GuildRecognition::Unknown,
        ),
        (
            vec![reply(200, Some("text/html"), "<html>")],
            GuildRecognition::Unknown,
        ),
        (
            vec![reply(200, Some(JSON), "{}")],
            GuildRecognition::Unknown,
        ),
        (
            vec![reply(200, Some(JSON), json!({"items": "none"}))],
            GuildRecognition::Unknown,
        ),
        (vec![reply(204, None, "")], GuildRecognition::Unknown),
        (
            vec![refused(500, "internal", json!({}))],
            GuildRecognition::Unknown,
        ),
        (
            vec![refused(429, "rate_limited", json!({}))],
            GuildRecognition::Unknown,
        ),
        (vec![reply(302, None, "")], GuildRecognition::Unknown),
    ] {
        let guild = Guild::answering(said).await;
        assert_eq!(guild.client.recognition().await, expected);
    }
}

#[tokio::test]
async fn an_id_cannot_reach_outside_its_own_place_in_the_address() {
    let guild = Guild::answering(vec![reply(204, None, ""), listed()]).await;
    let odd = GuildShareId("a/b?c#d e".into());
    let answer = guild.client.withdraw("../gws", &odd).await;
    assert_eq!(answer, GuildWithdrawalAnswer::Withdrawn);
    let mut odd_listing = listing();
    odd_listing.guild_workspace_id = "gws%2Fother".into();
    guild.client.list(&odd_listing).await;
    {
        let heard = guild.script.heard.lock().unwrap();
        let expected =
            format!("/guild/v1/workspaces/..%2Fgws/runtimes/{RUNTIME}/agents/a%2Fb%3Fc%23d%20e");
        assert_eq!(heard[0].address, expected);
        let expected =
            format!("/guild/v1/workspaces/gws%252Fother/runtimes/{RUNTIME}/agents/{SHARE}");
        assert_eq!(heard[1].address, expected);
    }
    // A part that would be dropped from the address is not sent at all.
    for part in ["", ".", ".."] {
        let share = GuildShareId(SHARE.into());
        let answer = guild.client.withdraw(part, &share).await;
        assert_eq!(answer, GuildWithdrawalAnswer::Refused);
        let mut odd_listing = listing();
        odd_listing.guild_workspace_id = part.into();
        let answer = guild.client.list(&odd_listing).await;
        assert_eq!(
            answer,
            GuildListingAnswer::Refused(GuildListingRefusal::Other)
        );
    }
    assert_eq!(guild.calls(), 2);
}

#[test]
fn only_https_is_spoken_to_guild() {
    let tokens = || Arc::new(Tokens::default());
    for plain in ["http://guild.example/", "http://127.0.0.1:8080/"] {
        let base = plain.parse().unwrap();
        let refused = GuildAgentDirectory::new(base, RUNTIME.into(), tokens());
        assert!(refused.is_err_and(|why| why.contains("HTTPS")));
    }
    let base = "https://guild.example/base/".parse().unwrap();
    assert!(GuildAgentDirectory::new(base, RUNTIME.into(), tokens()).is_ok());
}

#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);
impl std::io::Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Lines {
    type Writer = Self;
    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

#[tokio::test]
async fn what_is_written_down_names_the_refusal_and_nothing_either_side_sent() {
    let lines = Lines::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .without_time()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(lines.clone())
        .finish();
    let _tracing = tracing::subscriber::set_default(subscriber);

    let odd = json!({"request_id": "req with spaces\nand a line"});
    let guild = Guild::answering(vec![
        refused(409, "invalid_state", json!({"current": "stopped"})),
        refused(409, "code-nobody-knows", odd),
        reply(404, Some("text/html"), "<html>private page</html>"),
        refused(401, "unauthenticated", json!({})),
        refused(401, "unauthenticated", json!({})),
        listed(),
    ])
    .await;
    for _ in 0..4 {
        guild.list().await;
    }
    guild.withdraw().await;
    *guild.tokens.failing.lock().unwrap() = Some(ProducerTokenError::Invalid("private".into()));
    guild.list().await;

    let written = String::from_utf8(lines.0.lock().unwrap().clone()).unwrap();
    // What Guild calls each refusal, and its own id for the request.
    // A failure here names the case. It prints neither the log nor what
    // must not be in it.
    let expected = [
        "invalid_state",
        "req_synthetic_1",
        "code=\"other\"",
        "not_guilds",
        "unauthenticated",
        "why=\"token\"",
    ];
    for (case, expected) in expected.into_iter().enumerate() {
        assert!(written.contains(expected), "case {case} is missing");
    }
    // No token, no name, no owner, none of Guild's words for a developer,
    // and nothing of a page that was not Guild's.
    let private = [
        "synthetic-token",
        "Bearer",
        "Private name",
        "owner-a",
        "private detail",
        "private page",
        "code-nobody-knows",
        "req with spaces",
        "private",
    ];
    for (case, private) in private.into_iter().enumerate() {
        assert!(!written.contains(private), "case {case} was written");
    }
}

#[path = "desk_tests.rs"]
mod desk;

/// A server in the place of Guild and of the identity source this
/// service asks for its token, for a test elsewhere in this crate that
/// follows one piece of work to its Agent. This service asks for its
/// token as it does when deployed, and is given `granted`. The server
/// then knows this service, lists the share it is asked to as taking
/// work, has no other work open when it is asked, and gives the work it
/// is asked for.
pub(crate) struct WorkingGuild {
    script: Arc<Script>,
    client: Arc<GuildAgentDirectory>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for WorkingGuild {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl WorkingGuild {
    pub(crate) async fn giving(
        account: (&str, &str),
        granted: &str,
        agent_ref: &str,
        work: Value,
    ) -> Self {
        use crate::producer_token::{oauth::ClientCredentialsProvider, TokenAsk};
        let given = json!({"access_token": granted, "token_type": "Bearer", "expires_in": 3600});
        let listed = json!({"id": agent_ref, "state": "active"});
        let replies = vec![
            reply(200, Some(JSON), given),
            reply(200, Some(JSON), json!({"items": []})),
            reply(200, Some(JSON), listed),
            reply(200, Some(JSON), json!({"items": []})),
            reply(201, Some(JSON), work),
        ];
        let (script, address, task) = serve(replies).await;
        let origin = format!("http://{address}/").parse().unwrap();
        let ask = TokenAsk {
            scope: None,
            audience: None,
            user_agent: "CMA-Guild/1",
            logged_as: "Guild service token refresh",
        };
        let (id, proof) = account;
        let tokens = ClientCredentialsProvider::asking(&origin, id.into(), proof.into(), ask);
        let base = format!("http://{address}/guild/").parse().unwrap();
        let within = Duration::from_secs(5);
        let client =
            GuildAgentDirectory::build(base, RUNTIME.into(), tokens.unwrap(), within, false);
        Self {
            script,
            client: Arc::new(client.unwrap()),
            task,
        }
    }

    pub(crate) fn client(&self) -> Arc<GuildAgentDirectory> {
        self.client.clone()
    }

    /// The id Guild knows this service by.
    pub(crate) fn runtime_id(&self) -> String {
        RUNTIME.into()
    }

    /// Each call it was sent, in order: where to, with which headers,
    /// and what.
    pub(crate) fn heard(&self) -> Vec<String> {
        let heard = self.script.heard.lock().unwrap();
        let calls = heard.iter().map(|call| {
            let (address, headers, body) = (&call.address, &call.headers, &call.body);
            format!("{address} {headers:?} {body}")
        });
        calls.collect()
    }
}

/// This service's client for a Guild that runs on this machine and takes
/// `bearer` as the service's sign-in. Only a test reaches a Guild over
/// plain HTTP, or signs in with something fixed.
pub(crate) fn local_guild(
    origin: &str,
    runtime_id: &str,
    bearer: &str,
) -> Arc<GuildAgentDirectory> {
    struct Fixed(String);

    #[async_trait::async_trait]
    impl ProducerTokenProvider for Fixed {
        async fn token(&self) -> Result<ProducerToken, ProducerTokenError> {
            Ok(ProducerToken::new(self.0.clone()))
        }
    }

    let base = format!("{origin}/").parse().unwrap();
    let fixed = Arc::new(Fixed(bearer.to_owned()));
    let within = Duration::from_secs(3);
    let client = GuildAgentDirectory::build(base, runtime_id.to_owned(), fixed, within, false);
    Arc::new(client.unwrap())
}

#[tokio::test]
async fn how_a_listed_agent_stands_is_read_as_this_service_and_only_from_what_guild_says() {
    let agent = |state: &str| {
        let agent = json!({"id": GUILD_AGENT, "name": "Not read.", "state": state,
            "runtime_id": RUNTIME, "owner": {"type": "member", "id": "mem_1"}});
        reply(200, Some(JSON), agent)
    };
    let slow = {
        let mut slow = refused(429, "rate_limited", json!({}));
        slow.wait = Some("120".to_owned());
        slow
    };
    let unknown = GuildStanding::Unknown(None);
    for (said, expected) in [
        (agent("active"), GuildStanding::Listed),
        (agent("paused"), GuildStanding::Listed),
        // Guild took it off its list, whoever asked it to.
        (agent("archived"), GuildStanding::Removed),
        // A state Guild adds later is no answer, and neither is an
        // answer that names none.
        (agent("suspended"), unknown),
        (reply(200, Some(JSON), json!({"id": GUILD_AGENT})), unknown),
        (reply(200, Some(JSON), "not json"), unknown),
        (reply(204, None, ""), unknown),
        // A workspace this service is not connected to reads to it as
        // one that is not there.
        (
            refused(404, "not_found", json!({})),
            GuildStanding::NotConnected,
        ),
        (refused(403, "forbidden", json!({})), unknown),
        (
            refused(409, "invalid_state", json!({"current": "stopped"})),
            unknown,
        ),
        (refused(503, "unavailable", json!({})), unknown),
        (slow, GuildStanding::Unknown(Some(Duration::from_secs(120)))),
    ] {
        let guild = Guild::answering(vec![said]).await;
        let stands = guild.client.standing(WORKSPACE, GUILD_AGENT).await;
        assert_eq!(stands, expected);
        let heard = guild.script.heard.lock().unwrap();
        assert_eq!(heard.len(), 1);
        let call = &heard[0];
        let address = format!("/guild/v1/workspaces/{WORKSPACE}/agents/{GUILD_AGENT}");
        assert_eq!(
            (&call.method, call.address.as_str()),
            (&Asked::GET, address.as_str())
        );
        // As the service itself, which Guild lets read a workspace it is
        // connected to.
        assert_eq!(call.headers["acting-as"], RUNTIME);
        assert!(call.body.is_empty());
    }

    // An id that would reach outside its place is not asked about.
    let guild = Guild::answering(vec![]).await;
    assert_eq!(guild.client.standing(WORKSPACE, "..").await, unknown);
    assert_eq!(guild.calls(), 0);
}
