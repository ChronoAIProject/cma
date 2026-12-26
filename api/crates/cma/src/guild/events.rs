//! Reads a batch of Guild's events: a JSON array of CloudEvents. Of each
//! one only its id, its type and the few fields this service acts on are
//! looked at. Everything else is passed over unread, so a field or a kind
//! of event that Guild adds changes nothing here.
//!
//! One event that cannot be read does not fail its batch. Guild sends a
//! refused batch again for a day and then suspends the connection, and an
//! event lost here is made up for by asking Guild what is on offer.
use layer2_core::guild_shares::{
    valid_guild_workspace_id,
    work::{work_event_text, GuildWorkChange, GuildWorkEvent, MAX_OFFER_CANDIDATES},
};
use serde_json::Value;

/// What a batch held.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Batch {
    /// What is kept, in the order it arrived.
    pub events: Vec<GuildWorkEvent>,
    /// Events of a kind, or about something, this service does not act on.
    pub ignored: usize,
    /// Elements that could not be read as an event to keep.
    pub unreadable: usize,
}

/// `None` unless `body` is a JSON array. `runtime_id` is the id Guild knows
/// this service by: what is about another runtime is not kept.
pub(super) fn decode(body: &[u8], runtime_id: &str) -> Option<Batch> {
    let elements: Vec<Value> = serde_json::from_slice(body).ok()?;
    let mut batch = Batch::default();
    for element in &elements {
        match read(element, runtime_id) {
            Read::Kept(event) => batch.events.push(event),
            Read::Ignored => batch.ignored += 1,
            Read::Unreadable => batch.unreadable += 1,
        }
    }
    Some(batch)
}

enum Read {
    Kept(GuildWorkEvent),
    Ignored,
    Unreadable,
}

/// A value kept as an id or a state.
fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| work_event_text(text))
}

fn read(element: &Value, runtime_id: &str) -> Read {
    let (Some(event_id), Some(kind)) = (text(&element["id"]), element["type"].as_str()) else {
        return Read::Unreadable;
    };
    let data = &element["data"];
    let ours = |named: &Value| named.as_str() == Some(runtime_id);
    let change = match kind {
        "work_item.offered" => {
            let candidates: Vec<String> = data["candidates"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|party| party["type"].as_str() == Some("agent"))
                .filter_map(|party| text(&party["id"]))
                .take(MAX_OFFER_CANDIDATES)
                .map(str::to_owned)
                .collect();
            match text(&data["work_item"]["id"]) {
                Some(work_item_id) if !candidates.is_empty() => GuildWorkChange::WorkOffered {
                    work_item_id: work_item_id.to_owned(),
                    candidates,
                },
                _ => return Read::Unreadable,
            }
        }
        "work_item.moved" => {
            let run = &data["run"];
            // A run that began, or one held through another runtime.
            if !ours(&run["runtime_id"]) || run["state"].as_str() == Some("active") {
                return Read::Ignored;
            }
            let ids = (text(&data["work_item"]["id"]), text(&run["id"]));
            match (ids, text(&run["state"])) {
                ((Some(work_item_id), Some(run_id)), Some(state)) => GuildWorkChange::RunEnded {
                    work_item_id: work_item_id.to_owned(),
                    run_id: run_id.to_owned(),
                    state: state.to_owned(),
                },
                _ => return Read::Unreadable,
            }
        }
        "agent.updated" => {
            if !ours(&data["runtime_id"]) {
                return Read::Ignored;
            }
            match text(&data["id"]) {
                Some(agent_id) => GuildWorkChange::AgentChanged {
                    agent_id: agent_id.to_owned(),
                },
                None => return Read::Unreadable,
            }
        }
        "connection.updated" => {
            if !ours(&data["runtime_id"]) {
                return Read::Ignored;
            }
            GuildWorkChange::ConnectionChanged
        }
        "workspace.updated" => {
            let mut fields = data["fields"].as_array().into_iter().flatten();
            if !fields.any(|field| field.as_str() == Some("stopped")) {
                return Read::Ignored;
            }
            // Guild names `stopped` as true while the stop holds, and
            // leaves it out once it is over.
            GuildWorkChange::WorkspaceStopChanged {
                stopped: data["stopped"].as_bool() == Some(true),
            }
        }
        _ => return Read::Ignored,
    };
    let workspace = element["workspaceid"].as_str();
    let Some(guild_workspace_id) = workspace.filter(|id| valid_guild_workspace_id(id)) else {
        return Read::Unreadable;
    };
    let sequence = element["sequence"]
        .as_str()
        .filter(|digits| digits.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|digits| digits.parse().ok());
    Read::Kept(GuildWorkEvent {
        event_id: event_id.to_owned(),
        guild_workspace_id: guild_workspace_id.to_owned(),
        sequence,
        change,
    })
}

#[cfg(test)]
#[path = "events_tests.rs"]
mod tests;
