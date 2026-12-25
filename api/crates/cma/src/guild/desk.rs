//! Guild's work as this service's Agents take it and give it up: asking
//! for a work item, saying that it is still held, and saying how it
//! ended. Paths, bodies and error codes are Guild's `v1.0.0-draft.6`.
//!
//! Every call about held work carries the number Guild gave with it, and
//! is made as the Agent the share is listed as. Nothing Guild writes for
//! people is read out of a refusal, and no address in what Guild sends is
//! ever called.
use super::{passing, GuildAgentDirectory, Problem, Said};
use layer2_core::guild_shares::work::{
    work_event_text, GuildEndAnswer, GuildEnding, GuildKeepAnswer, GuildOpenWork, GuildRun,
    GuildRunHold, GuildTakeAnswer, GuildTakeRefusal, GuildTask, GuildTokens, GuildWorkDesk,
    HOLD_SECONDS,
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
const ACTING: &str = "Acting-As";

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
        "invalid_state" if problem.current.as_deref() == Some("stopped") => {
            GuildTakeRefusal::WorkspaceStopped
        }
        "limit_reached" => GuildTakeRefusal::Limit,
        _ if matches!(status.as_u16(), 403 | 404) => GuildTakeRefusal::NotConnected,
        _ => GuildTakeRefusal::Other,
    }
}

fn text(value: &Value, name: &str) -> String {
    let text = value.get(name).and_then(Value::as_str);
    text.unwrap_or_default().to_owned()
}

fn texts(value: Option<&Value>) -> Vec<String> {
    let items = value.and_then(Value::as_array).into_iter().flatten();
    items.filter_map(Value::as_str).map(str::to_owned).collect()
}

/// What was said of the work, oldest first whatever order Guild gives.
fn comments(value: Option<&Value>) -> Vec<String> {
    let items = value.and_then(Value::as_array).into_iter().flatten();
    let mut said: Vec<(&str, &str)> = items
        .filter_map(|item| {
            let at = item.get("created_at").and_then(Value::as_str);
            Some((at.unwrap_or_default(), item.get("text")?.as_str()?))
        })
        .collect();
    said.sort_by_key(|(at, _)| *at);
    said.into_iter().map(|(_, text)| text.to_owned()).collect()
}

/// The work as Guild gave it: its own names for it, and what it says the
/// work is. `Err` says whether the answer names work that has ended.
fn briefing(body: &[u8]) -> Result<(GuildRunHold, GuildTask), bool> {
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
    let item = said.get("work_item").filter(|item| item.is_object());
    let item = item.ok_or(false)?;
    let input = match item.get("input") {
        None | Some(Value::Null) => None,
        Some(Value::String(input)) => Some(input.clone()),
        Some(input) => Some(input.to_string()),
    };
    let task = GuildTask {
        title: text(item, "title"),
        goal: text(item, "goal"),
        acceptance: texts(item.get("acceptance_criteria")),
        input,
        comments: comments(said.get("comments")),
    };
    let hold = GuildRunHold {
        run_id: id.to_owned(),
        fence,
    };
    Ok((hold, task))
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
            Said::Done(StatusCode::CREATED, body) => match briefing(&body) {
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

    async fn keep(&self, run: &GuildRun, progress: &'static str) -> GuildKeepAnswer {
        let Some(hold) = &run.hold else {
            return GuildKeepAnswer::Over;
        };
        let Some(request) = self.held(run, hold, "heartbeat") else {
            return GuildKeepAnswer::Over;
        };
        // Guild may answer without its database. It then says so, and
        // counts the work as held all the same.
        let request = request
            .header("Prefer", "respond-async")
            .json(&json!({"lease_seconds":HOLD_SECONDS,"progress":progress}));
        match self.ask("heartbeat", request).await {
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
            GuildEnding::WaitingForWork => ("pause", json!({"until":{"type":"children"}})),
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

    async fn stopped(&self, guild_workspace_id: &str) -> Option<bool> {
        let request = self.request(Method::GET, &["v1", "workspaces", guild_workspace_id])?;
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
            let mut agents = texts(item.get("claimable_by"));
            agents.retain(|agent| work_event_text(agent));
            Some((id.to_owned(), agents))
        });
        let next = page.get("next_cursor").and_then(Value::as_str);
        let next = next.filter(|next| !next.is_empty() && next.len() <= MAX_CURSOR_BYTES);
        Some(GuildOpenWork {
            items: items.collect(),
            next: next.map(str::to_owned),
        })
    }
}
