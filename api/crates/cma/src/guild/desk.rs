//! Guild's work as this service's Agents take it and give it up: asking
//! for a work item, saying that it is still held, and saying how it
//! ended. The question and pause shapes follow Guild's `v1.0.0-draft.10`.
//!
//! Run operations carry the fence. A question carries the acting run and
//! is made as the Agent the share is listed as. Nothing Guild writes for
//! people is read out of a refusal, and no address in what Guild sends is
//! ever called.
use super::{passing, GuildAgentDirectory, Problem, Said, ACTING};
use cma_trigger::guild_shares::work::{
    work_event_text, GuildDirectory, GuildEndAnswer, GuildEnding, GuildKeepAnswer, GuildOpenWork,
    GuildQuestionReply, GuildRecognition, GuildResumeAnswer, GuildRun, GuildRunHold, GuildStanding,
    GuildTakeAnswer, GuildTakeRefusal, GuildTask, GuildTokens, GuildWait, GuildWorkDesk,
    HOLD_SECONDS, MAX_WAITED_REQUESTS,
};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

/// What Guild says a work item is can be long. Nothing else is.
const MAX_BRIEFING_BYTES: usize = 4 * 1024 * 1024;
/// Work items asked for at a time, the most Guild gives.
const OPEN_WORK_PAGE: &str = "200";
const MAX_CURSOR_BYTES: usize = 512;

const KEY: &str = "Idempotency-Key";
const FENCE: &str = "Fencing-Token";

/// Whether Guild no longer counts the work as held, and never will again:
/// it says so, or it no longer lets this service speak of the work.
fn over(status: StatusCode, problem: &Problem) -> bool {
    problem.run_ended || problem.code == "stale_fence" || matches!(status.as_u16(), 403 | 404)
}

/// Whether the same call is to be made again as it is.
fn again(status: StatusCode, problem: &Problem) -> bool {
    passing(status, problem) || problem.code == "idempotency_in_flight"
}

fn refusal(status: StatusCode, problem: &Problem) -> GuildTakeRefusal {
    match problem.code.as_str() {
        "not_claimable" => GuildTakeRefusal::NotOffered,
        "stale_fence" => GuildTakeRefusal::Over,
        "invalid_state" if problem.stopped => GuildTakeRefusal::WorkspaceStopped,
        "limit_reached" => GuildTakeRefusal::Limit,
        _ if matches!(status.as_u16(), 403 | 404) => GuildTakeRefusal::NotConnected,
        _ => GuildTakeRefusal::Other,
    }
}

/// Whether Guild says that work does not wait any more as this service left
/// it waiting: another attempt has it, it waits for something else, or it
/// waits for nothing. Every other refusal leaves that open.
fn superseded(problem: &Problem) -> bool {
    match problem.code.as_str() {
        "stale_fence" => true,
        "invalid_state" => problem.state.as_deref() == Some("waiting"),
        _ => false,
    }
}

/// The work as Guild gave it: its own names for it, and what it says the
/// work is. `Err` says whether the answer names work that has ended.
fn briefing(body: &[u8], work: &GuildRun) -> Result<(GuildRunHold, GuildTask), bool> {
    let said: Value = serde_json::from_slice(body).map_err(|_| false)?;
    let run = said.get("run").ok_or(false)?;
    let id = run.get("id").and_then(Value::as_str).ok_or(false)?;
    let fence = run.get("fence").and_then(Value::as_u64).ok_or(false)?;
    if !work_event_text(id) || fence == 0 {
        return Err(false);
    }
    if run.get("state").and_then(Value::as_str) != Some("active") {
        return Err(true);
    }
    let mut task = crate::guild::task::read(&said).ok_or(false)?;
    task.waited_for = waited_for(&said);
    let item = work.work_item_id.as_str();
    if said["work_item"]["id"] == item && run["work_item_id"] == item {
        task.originator = said["work_item"]["originator"]
            .as_str()
            .filter(|id| id.starts_with("mem_") && work_event_text(id))
            .map(str::to_owned);
        // A lost lease after asking can put this work back on offer
        // before anyone answers. Only wait for our own question.
        task.open_question = said["asks"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|ask| {
                ask["work_item_id"] == item
                    && ask["state"] == "open"
                    && ask["body"]["kind"] == "question"
                    && ask["from"]["type"] == "agent"
                    && ask["from"]["id"] == work.agent_ref
            })
            .and_then(|ask| ask["id"].as_str())
            .filter(|id| work_event_text(id))
            .map(str::to_owned);
    }
    let hold = GuildRunHold {
        run_id: id.to_owned(),
        fence,
    };
    Ok((hold, task))
}

/// The requests for access that work waits for, kept with it by Guild and
/// given back to the same Agent when it takes the work again.
fn continuation(requests: &[String]) -> String {
    json!({"access_requests":requests}).to_string()
}

fn waited_for(said: &Value) -> Vec<String> {
    let kept = said["continuation"].as_str().unwrap_or_default();
    let kept = serde_json::from_str::<Value>(kept).unwrap_or_default();
    let requests = kept["access_requests"].as_array().into_iter().flatten();
    let requests = requests.filter_map(Value::as_str);
    let requests = requests.filter(|id| work_event_text(id));
    requests
        .take(MAX_WAITED_REQUESTS)
        .map(str::to_owned)
        .collect()
}

/// What a turn used. This service names no price, so the cost is nought.
fn usage(tokens: Option<GuildTokens>) -> Value {
    match tokens {
        Some(tokens) => json!({"input_tokens":tokens.input,"output_tokens":tokens.output,
        "spend_micros":0}),
        None => Value::Null,
    }
}

impl GuildAgentDirectory {
    /// Whether Guild says that the Agent is out of the workspace. Guild
    /// takes the open work of such an Agent back, waiting or not, and one
    /// put into the workspace again gets none of it by that. When this
    /// service is disconnected all its Agents are out, which counts only
    /// from a Guild that knows this service: to any other it would look
    /// the same.
    async fn gone(&self, guild_workspace_id: &str, agent_ref: &str) -> bool {
        match self.standing(guild_workspace_id, agent_ref).await {
            GuildStanding::Removed => true,
            GuildStanding::NotConnected => self.recognition().await == GuildRecognition::Recognised,
            GuildStanding::Listed | GuildStanding::Unknown(_) => false,
        }
    }

    fn held(
        &self,
        run: &GuildRun,
        hold: &GuildRunHold,
        call: &str,
    ) -> Option<reqwest::RequestBuilder> {
        let (workspace, id) = (run.guild_workspace_id.as_str(), hold.run_id.as_str());
        let path = ["v1", "workspaces", workspace, "runs", id, call];
        let request = self.request(Method::POST, &path)?;
        let request = request.header(FENCE, hold.fence.to_string());
        Some(request.header(ACTING, &run.agent_ref))
    }
}

#[async_trait::async_trait]
impl GuildWorkDesk for GuildAgentDirectory {
    async fn take(&self, run: &GuildRun) -> GuildTakeAnswer {
        let (workspace, item) = (run.guild_workspace_id.as_str(), run.work_item_id.as_str());
        let path = ["v1", "workspaces", workspace, "work-items", item, "claim"];
        let Some(request) = self.request(Method::POST, &path) else {
            return GuildTakeAnswer::Refused(GuildTakeRefusal::Other);
        };
        let request = request
            .header(KEY, &run.ask_key)
            .header(ACTING, &run.agent_ref)
            .json(&json!({"lease_seconds":HOLD_SECONDS,"accepts_guidance":false}));
        match self.ask_within("claim", request, MAX_BRIEFING_BYTES).await {
            Said::Done(StatusCode::CREATED, body) => match briefing(&body, run) {
                Ok((hold, task)) => GuildTakeAnswer::Taken {
                    hold,
                    task: Box::new(task),
                },
                Err(true) => GuildTakeAnswer::Refused(GuildTakeRefusal::Over),
                Err(false) => GuildTakeAnswer::Later(None),
            },
            Said::Done(..) => GuildTakeAnswer::Later(None),
            Said::Refused(status, asked, problem) if again(status, &problem) => {
                GuildTakeAnswer::Later(asked)
            }
            Said::Refused(status, _, problem) => {
                GuildTakeAnswer::Refused(refusal(status, &problem))
            }
            Said::Nothing(asked, _) => GuildTakeAnswer::Later(asked),
        }
    }

    async fn prepare_question(
        &self,
        run: &GuildRun,
        text: &str,
    ) -> Result<String, GuildTakeRefusal> {
        let held = run.hold.as_ref().ok_or(GuildTakeRefusal::Over)?;
        // Repeating the original claim reads the same briefing only while
        // this run is active. No member id is kept on ordinary run rows.
        let member = match self.take(run).await {
            GuildTakeAnswer::Taken { hold, task } if held == &hold => {
                task.originator.ok_or(GuildTakeRefusal::Other)?
            }
            GuildTakeAnswer::Taken { .. } => return Err(GuildTakeRefusal::Over),
            GuildTakeAnswer::Refused(why) => return Err(why),
            GuildTakeAnswer::Later(_) => return Err(GuildTakeRefusal::Other),
        };
        Ok(json!({"to":{"type":"member","id":member},"text":text}).to_string())
    }

    async fn post_question(&self, run: &GuildRun, request: &str) -> GuildQuestionReply {
        use GuildQuestionReply as Reply;
        let Some(hold) = &run.hold else {
            return Reply::Over;
        };
        let path = [
            "v1",
            "workspaces",
            &run.guild_workspace_id,
            "work-items",
            &run.work_item_id,
            "asks",
        ];
        let Some(call) = self.request(Method::POST, &path) else {
            return Reply::Refused;
        };
        let call = call
            .header(ACTING, &run.agent_ref)
            .header("Acting-Run", &hold.run_id)
            .header(KEY, format!("{}-question", run.ask_key))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(request.to_owned());
        match self.ask("question", call).await {
            Said::Done(StatusCode::CREATED, body) => {
                let ask = serde_json::from_slice::<Value>(&body).ok();
                ask.filter(|ask| ask["work_item_id"] == run.work_item_id)
                    .and_then(|ask| {
                        ask["id"]
                            .as_str()
                            .filter(|id| work_event_text(id))
                            .map(str::to_owned)
                    })
                    .map_or(Reply::Later(None), Reply::Posted)
            }
            Said::Done(..) => Reply::Later(None),
            Said::Refused(status, _, problem) if over(status, &problem) => Reply::Over,
            Said::Refused(status, wait, problem) if again(status, &problem) => Reply::Later(wait),
            Said::Refused(_, _, problem) if problem.code == "limit_reached" => Reply::Limit,
            Said::Refused(..) => Reply::Refused,
            Said::Nothing(wait, _) => Reply::Later(wait),
        }
    }

    async fn keep(&self, run: &GuildRun, progress: &'static str) -> GuildKeepAnswer {
        let Some(hold) = &run.hold else {
            return GuildKeepAnswer::Over;
        };
        let Some(request) = self.held(run, hold, "heartbeat") else {
            return GuildKeepAnswer::Over;
        };
        let request = request.json(&json!({"lease_seconds":HOLD_SECONDS,"progress":progress}));
        match self.ask("heartbeat", request).await {
            // An older Guild may say that it counts the work as held
            // without having reached its database. That reads the same.
            Said::Done(StatusCode::OK | StatusCode::ACCEPTED, body) => {
                let said = serde_json::from_slice::<Value>(&body).ok();
                let state = said.as_ref().and_then(|said| said.get("state")?.as_str());
                match state {
                    Some("active") => GuildKeepAnswer::Kept,
                    Some(_) => GuildKeepAnswer::Over,
                    None => GuildKeepAnswer::Later(None),
                }
            }
            Said::Done(..) => GuildKeepAnswer::Later(None),
            Said::Refused(status, _, problem) if over(status, &problem) => GuildKeepAnswer::Over,
            // A refusal that does not end the work leaves it held or not
            // as it was. Guild is told again.
            Said::Refused(_, asked, _) | Said::Nothing(asked, _) => GuildKeepAnswer::Later(asked),
        }
    }

    async fn end(
        &self,
        run: &GuildRun,
        key: &str,
        ending: &GuildEnding,
        tokens: Option<GuildTokens>,
    ) -> GuildEndAnswer {
        let Some(hold) = &run.hold else {
            return GuildEndAnswer::Over;
        };
        let (call, mut body) = match ending {
            GuildEnding::Done { answer } => ("submit", json!({"result":{"summary":answer}})),
            GuildEnding::GivenBack { why, counts } => {
                ("release", json!({"reason":why,"counts":counts}))
            }
            GuildEnding::Failed { code, what, again } => (
                "fail",
                json!({"failure":{"code":code,"message":what},"retryable":again}),
            ),
            GuildEnding::Waiting { why } => (
                "pause",
                json!({"until":{"type":"authorization","reason":why}}),
            ),
            GuildEnding::WaitingForAnswer { ask_id } => {
                ("pause", json!({"until":{"type":"asks","ask_ids":[ask_id]}}))
            }
            GuildEnding::WaitingForWork => ("pause", json!({"until":{"type":"children"}})),
            GuildEnding::WaitingForAccess { why, requests } => (
                "pause",
                json!({"until":{"type":"authorization","reason":why},
                "continuation":continuation(requests)}),
            ),
        };
        if let (Some(body), Some(_)) = (body.as_object_mut(), tokens) {
            body.insert("usage".into(), usage(tokens));
        }
        let Some(request) = self.held(run, hold, call) else {
            return GuildEndAnswer::Refused;
        };
        match self.ask(call, request.header(KEY, key).json(&body)).await {
            Said::Done(..) => GuildEndAnswer::Accepted,
            Said::Refused(status, _, problem) if over(status, &problem) => GuildEndAnswer::Over,
            Said::Refused(_, _, problem) if problem.code == "idempotency_conflict" => {
                GuildEndAnswer::KeyUsed
            }
            Said::Refused(status, asked, problem) if again(status, &problem) => {
                GuildEndAnswer::Later(asked)
            }
            Said::Refused(_, _, problem) if problem.code == "open_children" => {
                GuildEndAnswer::Unfinished
            }
            Said::Refused(..) => GuildEndAnswer::Refused,
            Said::Nothing(asked, _) => GuildEndAnswer::Later(asked),
        }
    }

    async fn resume(&self, wait: &GuildWait, word: &str, note: &'static str) -> GuildResumeAnswer {
        let work = &wait.work;
        let path = [
            "v1",
            "workspaces",
            &work.guild_workspace_id,
            "work-items",
            &work.work_item_id,
            "resume",
        ];
        let Some(request) = self.request(Method::POST, &path) else {
            return GuildResumeAnswer::Refused;
        };
        let request = request
            .header(ACTING, &work.agent_ref)
            .header(KEY, wait.key(word))
            .json(&json!({"run_id":work.run_id,"note":note}));
        match self.ask("resume", request).await {
            Said::Done(..) => GuildResumeAnswer::Resumed,
            Said::Refused(status, asked, problem) if again(status, &problem) => {
                GuildResumeAnswer::Later(asked)
            }
            Said::Refused(status, _, problem) => match refusal(status, &problem) {
                GuildTakeRefusal::WorkspaceStopped => GuildResumeAnswer::Stopped,
                _ if superseded(&problem) => GuildResumeAnswer::Over,
                // What Guild says of the Agent or of this service, and not
                // of the work.
                GuildTakeRefusal::NotConnected
                    if self.gone(&work.guild_workspace_id, &work.agent_ref).await =>
                {
                    GuildResumeAnswer::Over
                }
                _ => GuildResumeAnswer::Refused,
            },
            Said::Nothing(asked, _) => GuildResumeAnswer::Later(asked),
        }
    }

    async fn stopped(&self, guild_workspace_id: &str) -> Option<bool> {
        // Asked as this service's place in the workspace: Guild shows a
        // workspace to nobody who is only a service.
        let request = self.request(Method::GET, &["v1", "workspaces", guild_workspace_id])?;
        let request = request.header(ACTING, &self.runtime_id);
        let Said::Done(StatusCode::OK, body) = self.ask("workspace", request).await else {
            return None;
        };
        let workspace: Value = serde_json::from_slice(&body).ok()?;
        workspace.get("id")?.as_str()?;
        Some(workspace.get("stopped").is_some_and(Value::is_object))
    }

    /// Asked once for all of this service's Agents in the workspace, as
    /// the service itself. A Guild that does not know this way of asking
    /// refuses, and nothing is asked in its place.
    async fn open_work(
        &self,
        guild_workspace_id: &str,
        after: Option<&str>,
    ) -> Option<GuildOpenWork> {
        let path = ["v1", "workspaces", guild_workspace_id, "work-items"];
        let mut query = vec![("claimable", "true"), ("limit", OPEN_WORK_PAGE)];
        query.extend(after.map(|after| ("cursor", after)));
        let request = self.request(Method::GET, &path)?;
        let request = request.header(ACTING, &self.runtime_id).query(&query);
        let said = self
            .ask_within("open_work", request, MAX_BRIEFING_BYTES)
            .await;
        let Said::Done(StatusCode::OK, body) = said else {
            return None;
        };
        let page: Value = serde_json::from_slice(&body).ok()?;
        let items = page.get("items")?.as_array()?.iter().filter_map(|item| {
            let id = item.get("id")?.as_str().filter(|id| work_event_text(id))?;
            let agents = item.get("claimable_by").and_then(Value::as_array);
            let agents = agents.into_iter().flatten().filter_map(Value::as_str);
            let agents = agents.filter(|agent| work_event_text(agent));
            Some((id.to_owned(), agents.map(str::to_owned).collect()))
        });
        let next = page.get("next_cursor").and_then(Value::as_str);
        let next = next.filter(|next| !next.is_empty() && next.len() <= MAX_CURSOR_BYTES);
        Some(GuildOpenWork {
            items: items.collect(),
            next: next.map(str::to_owned),
        })
    }
}
