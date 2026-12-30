//! Guild's register of the Agents shared with its workspaces, called as
//! this service's own account. Paths, bodies and error codes are Guild's
//! `v1.0.0-draft.6`, and what stood in the way of a call is also read
//! as `v1.0.0-draft.9` says it. A listing says what `v1.0.0-draft.8`
//! lets it say an Agent can do. An answer counts as Guild's only when it
//! reads as one: a refusal has to be Guild's own error document, so that
//! a wrong address or something in front of Guild is never taken for it.
use crate::producer_token::ProducerTokenProvider;
use cma_trigger::guild_shares::{
    work::{
        work_event_text, GuildDirectory, GuildListing, GuildListingAnswer, GuildListingRefusal,
        GuildRecognition, GuildStanding, GuildWithdrawalAnswer,
    },
    GuildShareId,
};
use reqwest::{header, Method, StatusCode, Url};
use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

/// How Guild labels a refusal of its own.
const PROBLEM: &str = "application/problem+json";
/// No answer is read at greater length, but for what a work item is.
const MAX_ANSWER_BYTES: usize = 256 * 1024;
const MAX_PROBLEM_BYTES: usize = 16 * 1024;
const ANSWER_WITHIN: Duration = Duration::from_secs(10);
const CONNECT_WITHIN: Duration = Duration::from_secs(3);
/// The longest wait Guild is taken at its word for.
const LONGEST_WAIT_SECONDS: u64 = 3600;
/// Names whom a call is made as: this service, or one of its Agents.
const ACTING: &str = "Acting-As";

pub(crate) struct GuildAgentDirectory {
    http: reqwest::Client,
    base: Url,
    runtime_id: String,
    tokens: Arc<dyn ProducerTokenProvider>,
}

/// What Guild says of a request it refuses. Its words for a developer are
/// never read out of the answer.
struct Problem {
    code: String,
    request_id: Option<String>,
    /// Guild says that those who run it have stopped the workspace.
    stopped: bool,
    limit: Option<String>,
    /// The parts of the request Guild found fault with.
    fields: Vec<String>,
    /// Guild says that the work the call was about is no longer held.
    run_ended: bool,
}

enum Said {
    Done(StatusCode, Vec<u8>),
    /// Guild's own refusal, and how long it asked to be left alone.
    Refused(StatusCode, Option<Duration>, Problem),
    /// Nothing that can be taken as Guild's answer.
    Nothing(Option<Duration>, &'static str),
}

/// The codes this service tells apart, as labels of what is counted.
fn label(code: &str) -> &'static str {
    const KNOWN: [&str; 15] = [
        "invalid_request",
        "unauthenticated",
        "forbidden",
        "not_found",
        "invalid_state",
        "not_claimable",
        "stale_fence",
        "idempotency_conflict",
        "idempotency_in_flight",
        "limit_reached",
        "payload_too_large",
        "rate_limited",
        "internal",
        "identity_unavailable",
        "unavailable",
    ];
    let known = KNOWN.into_iter().find(|known| *known == code);
    known.unwrap_or("other")
}

/// How long the answer asks to be left alone: seconds, or a time of day.
fn wait(headers: &header::HeaderMap) -> Option<Duration> {
    let value = headers.get(header::RETRY_AFTER)?.to_str().ok()?.trim();
    let seconds = value.parse().ok().or_else(|| {
        let at = httpdate::parse_http_date(value).ok()?;
        Some(at.duration_since(SystemTime::now()).ok()?.as_secs())
    })?;
    Some(Duration::from_secs(seconds.clamp(1, LONGEST_WAIT_SECONDS)))
}

/// Whether a refusal says that the workspace is stopped. Guild names
/// what stood in the way under `conflict`, and before `v1.0.0-draft.9`
/// in the one word `current`, which it still sends beside it for a time.
/// The older is read only where the newer says nothing of a stop.
fn stopped(said: &serde_json::Value) -> bool {
    let newer = said.get("conflict").and_then(|way| way.get("stopped"));
    match newer.and_then(serde_json::Value::as_bool) {
        Some(stopped) => stopped,
        None => said.get("current").and_then(|word| word.as_str()) == Some("stopped"),
    }
}

fn problem(status: StatusCode, labelled: Option<&str>, body: &[u8]) -> Option<Problem> {
    let media = labelled?.split(';').next()?.trim();
    if !media.eq_ignore_ascii_case(PROBLEM) || body.len() > MAX_PROBLEM_BYTES {
        return None;
    }
    let said: serde_json::Value = serde_json::from_slice(body).ok()?;
    if said.get("status")?.as_u64()? != u64::from(status.as_u16()) {
        return None;
    }
    let word = |name: &str| {
        let word = said.get(name)?.as_str()?;
        work_event_text(word).then(|| word.to_owned())
    };
    let fields = said.get("errors").and_then(|errors| errors.as_array());
    let fields = fields.into_iter().flatten();
    Some(Problem {
        code: word("code")?,
        request_id: word("request_id"),
        stopped: stopped(&said),
        limit: word("limit"),
        fields: fields
            .filter_map(|error| error.get("field")?.as_str().map(str::to_owned))
            .collect(),
        run_ended: said.get("run_ended").and_then(|ended| ended.as_bool()) == Some(true),
    })
}

/// Whether a refusal of Guild's passes by itself, with nobody changing
/// anything.
fn passing(status: StatusCode, problem: &Problem) -> bool {
    status.is_server_error()
        || matches!(status.as_u16(), 401 | 408 | 425 | 429)
        || matches!(
            problem.code.as_str(),
            "unauthenticated"
                | "rate_limited"
                | "internal"
                | "identity_unavailable"
                | "unavailable"
        )
}

fn refusal(problem: &Problem) -> GuildListingRefusal {
    let named = |field: &str| problem.fields.iter().any(|named| named == field);
    match problem.code.as_str() {
        "invalid_state" if problem.stopped => GuildListingRefusal::WorkspaceStopped,
        "limit_reached" if problem.limit.as_deref() == Some("agents_per_workspace") => {
            GuildListingRefusal::WorkspaceFull
        }
        "invalid_request" if named("/owner/id") => GuildListingRefusal::OwnerNotMember,
        "forbidden" => GuildListingRefusal::NotPermitted,
        "not_found" => GuildListingRefusal::NotConnected,
        _ => GuildListingRefusal::Other,
    }
}

/// Guild's id for the Agent in the answer to a listing.
fn agent_ref(body: &[u8]) -> Option<String> {
    let agent: serde_json::Value = serde_json::from_slice(body).ok()?;
    let id = agent.get("id")?.as_str()?;
    work_event_text(id).then(|| id.to_owned())
}

/// How Guild says an Agent of this service stands. A state this version
/// does not know is no answer: Guild may mean by it what neither of the
/// others does.
fn standing(body: &[u8]) -> GuildStanding {
    let agent = serde_json::from_slice::<serde_json::Value>(body).ok();
    let state = agent
        .as_ref()
        .and_then(|agent| agent.get("state")?.as_str());
    match state {
        Some("active" | "paused") => GuildStanding::Listed,
        Some("archived") => GuildStanding::Removed,
        _ => GuildStanding::Unknown(None),
    }
}

/// Whether the answer is a page of this service's connections.
fn connections(body: &[u8]) -> bool {
    let page = serde_json::from_slice::<serde_json::Value>(body).ok();
    page.is_some_and(|page| page.get("items").is_some_and(|items| items.is_array()))
}

impl GuildAgentDirectory {
    /// `base` is where the deployment's Guild is. Nothing but HTTPS is
    /// spoken, and a redirect is an answer that is never followed.
    pub(crate) fn new(
        base: Url,
        runtime_id: String,
        tokens: Arc<dyn ProducerTokenProvider>,
    ) -> Result<Self, &'static str> {
        if base.scheme() != "https" {
            return Err("the Guild address must be HTTPS");
        }
        Self::build(base, runtime_id, tokens, ANSWER_WITHIN, true)
    }

    fn build(
        base: Url,
        runtime_id: String,
        tokens: Arc<dyn ProducerTokenProvider>,
        within: Duration,
        https_only: bool,
    ) -> Result<Self, &'static str> {
        let http = cma_kit_http::outgoing::no_redirect_client()
            .timeout(within)
            .connect_timeout(CONNECT_WITHIN.min(within))
            .retry(reqwest::retry::never())
            .https_only(https_only)
            .user_agent("CMA-Guild/1")
            .build()
            .map_err(|_| "cannot construct the Guild client")?;
        Ok(Self {
            http,
            base,
            runtime_id,
            tokens,
        })
    }

    /// The address of `path` under the base. Each part is one segment
    /// whatever it holds.
    fn at(&self, path: &[&str]) -> Option<Url> {
        let odd = |part: &&str| part.is_empty() || matches!(*part, "." | "..");
        if path.iter().any(odd) {
            return None;
        }
        let mut url = self.base.clone();
        url.path_segments_mut().ok()?.pop_if_empty().extend(path);
        Some(url)
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> Result<reqwest::Response, Said> {
        let unanswered = |_| Said::Nothing(None, "unanswered");
        let again = request.try_clone().ok_or(Said::Nothing(None, "request"))?;
        let token = self.tokens.token().await;
        let token = token.map_err(|_| Said::Nothing(None, "token"))?;
        let sent = request.bearer_auth(token.bearer()).send().await;
        let answer = sent.map_err(unanswered)?;
        if answer.status() != StatusCode::UNAUTHORIZED {
            return Ok(answer);
        }
        // The token may have been taken back since it was given. A fresh
        // one is tried once.
        let fresh = self.tokens.rejected(&token).await;
        match fresh.map_err(|_| Said::Nothing(None, "token"))? {
            Some(fresh) => {
                drop(answer);
                let sent = again.bearer_auth(fresh.bearer()).send().await;
                sent.map_err(unanswered)
            }
            None => Ok(answer),
        }
    }

    async fn ask(&self, call: &'static str, request: reqwest::RequestBuilder) -> Said {
        self.ask_within(call, request, MAX_ANSWER_BYTES).await
    }

    /// Asks where the answer may be as long as `limit`.
    async fn ask_within(
        &self,
        call: &'static str,
        request: reqwest::RequestBuilder,
        limit: usize,
    ) -> Said {
        let said = match self.send(request).await {
            Ok(answer) => read(answer, limit).await,
            Err(said) => said,
        };
        note(call, &said);
        said
    }

    fn request(&self, method: Method, path: &[&str]) -> Option<reqwest::RequestBuilder> {
        let accepted = "application/json, application/problem+json";
        let request = self.http.request(method, self.at(path)?);
        Some(request.header(header::ACCEPT, accepted))
    }

    fn agent(
        &self,
        method: Method,
        guild_workspace_id: &str,
        share: &GuildShareId,
    ) -> Option<reqwest::RequestBuilder> {
        let (runtime, share) = (self.runtime_id.as_str(), share.as_str());
        let path = [
            "v1",
            "workspaces",
            guild_workspace_id,
            "runtimes",
            runtime,
            "agents",
            share,
        ];
        self.request(method, &path)
    }
}

async fn read(mut answer: reqwest::Response, limit: usize) -> Said {
    let status = answer.status();
    let asked = wait(answer.headers());
    let labelled = answer.headers().get(header::CONTENT_TYPE);
    let labelled = labelled.and_then(|label| label.to_str().ok().map(str::to_owned));
    let mut body = Vec::new();
    loop {
        match answer.chunk().await {
            Ok(Some(chunk)) if body.len() + chunk.len() <= limit => {
                body.extend_from_slice(&chunk);
            }
            Ok(Some(_)) => return Said::Nothing(asked, "too_long"),
            Ok(None) => break,
            Err(_) => return Said::Nothing(asked, "unanswered"),
        }
    }
    if status.is_success() {
        return Said::Done(status, body);
    }
    match problem(status, labelled.as_deref(), &body) {
        Some(problem) => Said::Refused(status, asked, problem),
        None => Said::Nothing(asked, "not_guilds"),
    }
}

/// Counts every call, and writes down each that did not go through. The
/// line holds what Guild calls the refusal and nothing either side sent.
fn note(call: &'static str, said: &Said) {
    let outcome = match said {
        Said::Done(..) => "done",
        Said::Refused(_, _, problem) => label(&problem.code),
        Said::Nothing(_, why) => *why,
    };
    metrics::counter!("cma_guild_calls_total", "call" => call, "outcome" => outcome).increment(1);
    match said {
        Said::Done(..) => {}
        Said::Refused(status, _, problem) => tracing::info!(
            call,
            status = status.as_u16(),
            code = label(&problem.code),
            request_id = problem.request_id.as_deref(),
            "Guild refused a call"
        ),
        Said::Nothing(_, why) => tracing::warn!(call, why = *why, "Guild did not answer a call"),
    }
}

#[async_trait::async_trait]
impl GuildDirectory for GuildAgentDirectory {
    async fn list(&self, listing: &GuildListing) -> GuildListingAnswer {
        // Guild forgets what a listing does not say again, so each says
        // all of it.
        let mut body = serde_json::json!({
            "name": listing.name,
            "owner": {"type": "person", "id": listing.owner.as_str()},
            "access": "owner",
            "state": listing.availability.as_str(),
            "max_concurrent_runs": 1,
        });
        if listing.values {
            body["supports"] = serde_json::json!(values::SUPPORTS);
        }
        let workspace = &listing.guild_workspace_id;
        let Some(request) = self.agent(Method::PUT, workspace, &listing.share_id) else {
            return GuildListingAnswer::Refused(GuildListingRefusal::Other);
        };
        match self.ask("list", request.json(&body)).await {
            // A Guild from before work asked for values refuses what it
            // does not know of, and has listed nothing.
            Said::Refused(_, _, problem) if listing.values && values::unknown_to(&problem) => {
                GuildListingAnswer::NoValues
            }
            Said::Done(StatusCode::OK, body) => match agent_ref(&body) {
                Some(agent_ref) => GuildListingAnswer::Listed { agent_ref },
                None => GuildListingAnswer::Later(None),
            },
            Said::Done(..) => GuildListingAnswer::Later(None),
            Said::Refused(status, asked, problem) if passing(status, &problem) => {
                GuildListingAnswer::Later(asked)
            }
            Said::Refused(_, _, problem) => GuildListingAnswer::Refused(refusal(&problem)),
            Said::Nothing(asked, _) => GuildListingAnswer::Later(asked),
        }
    }

    async fn withdraw(
        &self,
        guild_workspace_id: &str,
        share: &GuildShareId,
    ) -> GuildWithdrawalAnswer {
        let Some(request) = self.agent(Method::DELETE, guild_workspace_id, share) else {
            return GuildWithdrawalAnswer::Refused;
        };
        match self.ask("withdraw", request).await {
            Said::Done(StatusCode::NO_CONTENT, _) => GuildWithdrawalAnswer::Withdrawn,
            Said::Done(..) => GuildWithdrawalAnswer::Later(None),
            Said::Refused(status, asked, problem) if passing(status, &problem) => {
                GuildWithdrawalAnswer::Later(asked)
            }
            Said::Refused(_, _, problem) => match refusal(&problem) {
                GuildListingRefusal::NotConnected => GuildWithdrawalAnswer::NotConnected,
                GuildListingRefusal::NotPermitted => GuildWithdrawalAnswer::NotPermitted,
                _ => GuildWithdrawalAnswer::Refused,
            },
            Said::Nothing(asked, _) => GuildWithdrawalAnswer::Later(asked),
        }
    }

    /// Read as this service, which Guild lets read the Agents of a
    /// workspace it is connected to. A workspace it is not connected to
    /// reads to it as one that is not there, and Guild keeps every Agent
    /// it ever listed, so that is what a missing Agent means.
    async fn standing(&self, guild_workspace_id: &str, agent_ref: &str) -> GuildStanding {
        let path = ["v1", "workspaces", guild_workspace_id, "agents", agent_ref];
        let Some(request) = self.request(Method::GET, &path) else {
            return GuildStanding::Unknown(None);
        };
        let request = request.header(ACTING, &self.runtime_id);
        match self.ask("standing", request).await {
            Said::Done(StatusCode::OK, body) => standing(&body),
            Said::Done(..) => GuildStanding::Unknown(None),
            Said::Refused(status, asked, problem) if passing(status, &problem) => {
                GuildStanding::Unknown(asked)
            }
            Said::Refused(_, asked, problem) => match problem.code.as_str() {
                "not_found" => GuildStanding::NotConnected,
                _ => GuildStanding::Unknown(asked),
            },
            Said::Nothing(asked, _) => GuildStanding::Unknown(asked),
        }
    }

    /// Asks for the workspaces this service is connected to, which Guild
    /// answers to the registered service's own account and to nobody else.
    async fn recognition(&self) -> GuildRecognition {
        let path = ["v1", "runtimes", self.runtime_id.as_str(), "connections"];
        let Some(request) = self.request(Method::GET, &path) else {
            return GuildRecognition::Unrecognised;
        };
        match self
            .ask("recognition", request.query(&[("limit", "1")]))
            .await
        {
            Said::Done(StatusCode::OK, body) if connections(&body) => GuildRecognition::Recognised,
            Said::Refused(_, _, problem)
                if matches!(
                    problem.code.as_str(),
                    "not_found" | "forbidden" | "unauthenticated"
                ) =>
            {
                GuildRecognition::Unrecognised
            }
            _ => GuildRecognition::Unknown,
        }
    }
}

#[path = "desk.rs"]
mod desk;
#[path = "values.rs"]
mod values;

#[cfg(test)]
#[path = "directory_tests.rs"]
mod tests;
#[cfg(test)]
pub(crate) use tests::{local_guild, ListingGuild, WorkingGuild};
