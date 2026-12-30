//! The values Guild asks for with a work item, as a result carries them
//! and as Guild finds fault with them. Field names are Guild's
//! `v1.0.0-draft.8`, the first to have them. A Guild older than that
//! names none, takes results as before, and is told nothing of them.
use super::{GuildAgentDirectory, Problem, Said, ACTING};
use cma_trigger::guild_shares::work::{GuildRun, GuildWantedAnswer};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

/// What a work item is can be long, as when it is given.
const MAX_ITEM_BYTES: usize = 4 * 1024 * 1024;
/// Where Guild names the values of a result it finds fault with. One
/// value is named below it.
const VALUES_AT: &str = "/result/output/values";
/// What an Agent listed with it is to Guild: one that hands in the
/// values a work item asks for.
pub(super) const SUPPORTS: [&str; 1] = ["expected_values"];
/// How a Guild that knows nothing of `supports` names it in a refusal.
const SUPPORTS_AT: &str = "/supports";

/// The result of finished work as Guild takes it. Without values it is
/// what it was before Guild asked for any.
pub(super) fn result(answer: &str, values: Option<&str>) -> Value {
    let values = values.and_then(|values| serde_json::from_str::<Value>(values).ok());
    match values {
        Some(values) => json!({"result":{"summary":answer,"output":{"values":values}}}),
        None => json!({"result":{"summary":answer}}),
    }
}

/// Whether Guild refused a result for a value in it, or for the lack of
/// one. Only where it found the fault is read, and none of its words.
pub(super) fn refused(problem: &Problem) -> bool {
    let below = |rest: &str| rest.is_empty() || rest.starts_with('/');
    let of_values = |field: &String| field.strip_prefix(VALUES_AT).is_some_and(below);
    problem.code == "invalid_request" && problem.fields.iter().any(of_values)
}

/// Whether Guild refused a listing because it does not know `supports`:
/// it is older than the values, and lists the Agent without them.
pub(super) fn unknown_to(problem: &Problem) -> bool {
    let supports = |field: &String| field == SUPPORTS_AT;
    problem.code == "invalid_request" && problem.fields.iter().any(supports)
}

impl GuildAgentDirectory {
    /// What the work item asks for now, read as the Agent that holds it.
    pub(super) async fn wanted_now(&self, run: &GuildRun) -> GuildWantedAnswer {
        let (workspace, item) = (run.guild_workspace_id.as_str(), run.work_item_id.as_str());
        let path = ["v1", "workspaces", workspace, "work-items", item];
        let Some(request) = self.request(Method::GET, &path) else {
            return GuildWantedAnswer::Later;
        };
        let request = request.header(ACTING, &run.agent_ref);
        let said = self.ask_within("work_item", request, MAX_ITEM_BYTES);
        match said.await {
            Said::Done(StatusCode::OK, body) => {
                let said = serde_json::from_slice::<Value>(&body).ok();
                match said.filter(|said| said["id"] == item) {
                    Some(said) => GuildWantedAnswer::Listed(crate::guild::task::wanted(&said)),
                    None => GuildWantedAnswer::Later,
                }
            }
            // Guild no longer lets this Agent read the work.
            Said::Refused(status, _, _) if matches!(status.as_u16(), 403 | 404) => {
                GuildWantedAnswer::Over
            }
            _ => GuildWantedAnswer::Later,
        }
    }
}
