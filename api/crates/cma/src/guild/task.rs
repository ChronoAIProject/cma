//! What Guild says a work item is, as the task an Agent is given. Field
//! names and values are Guild's `v1.0.0-draft.6`.
//!
//! Every word taken from it was written by the workspace's people or its
//! other agents.
//!
//! Of what Guild says when it gives the work, these are read: `work_item`
//! (its `id`, `title`, `goal`, `acceptance_criteria`, `input`, `resources`
//! and, from `v1.0.0-draft.8` on, `expected_values`), `department` (its
//! `instructions`), `inherited_resources`,
//! `related`, `asks`, `comments`, `guidance` and `earlier_runs`. `run` is
//! read where the work is taken, and nothing of it is given to the Agent.
//!
//! These are not read. A field Guild adds later is to be checked against
//! this list.
//! - `agent_resources`: what the workspace has on record as the Agent's
//!   own. An Agent is listed there with none, and what it can reach is
//!   its owner's to set, here.
//! - `skills`: the Agent's as the workspace lists them. An Agent has the
//!   skills its owner installed, and a workspace adds none.
//! - `peers`: other open work beside this, named so that those who do it
//!   can be sent messages. Nothing here sends one.
//! - `continuation`: what the same Agent last saved for the work. Nothing
//!   is saved for it here, so there is nothing of its own to give back.
//! - `extensions`, on the work item and on the department: data that
//!   belongs to some other product. It says nothing to the Agent.
use cma_trigger::guild_shares::work::{
    GuildAttempt, GuildRelatedWork, GuildReplied, GuildResource, GuildTask, GuildTaskReply,
    GuildValueKind, GuildWantedValue,
};
use serde_json::Value;

fn text(value: &Value, name: &str) -> String {
    let text = value.get(name).and_then(Value::as_str);
    text.unwrap_or_default().to_owned()
}

/// The part of `value` called `name`, when it has parts of its own.
fn part<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    value.get(name).filter(|part| part.is_object())
}

fn items(value: Option<&Value>) -> impl Iterator<Item = &Value> {
    value.and_then(Value::as_array).into_iter().flatten()
}

fn texts(value: Option<&Value>) -> Vec<String> {
    let texts = items(value).filter_map(Value::as_str);
    texts.map(str::to_owned).collect()
}

/// A time as Guild writes one, in parts that sort as time does: Guild
/// writes them all in one zone, and leaves out a fraction that is zero.
fn when(at: Option<&Value>) -> (&str, &str) {
    let at = at.and_then(Value::as_str).unwrap_or_default();
    let at = at.trim_end_matches('Z');
    at.split_once('.').unwrap_or((at, ""))
}

/// The text of each of `items`, oldest first whatever order Guild gives.
fn written<'a>(items: impl Iterator<Item = &'a Value>) -> Vec<String> {
    let mut said: Vec<(_, &str)> = items
        .filter_map(|item| Some((when(item.get("created_at")), item.get("text")?.as_str()?)))
        .collect();
    said.sort_by_key(|(at, _)| *at);
    said.into_iter().map(|(_, text)| text.to_owned()).collect()
}

/// What was left for whoever does this work. What was put to this Agent
/// about other work is no part of this task.
fn messages(value: Option<&Value>, item: &Value) -> Vec<String> {
    let id = item.get("id").and_then(Value::as_str);
    written(items(value).filter(|message| {
        let about = message.get("work_item_id").and_then(Value::as_str);
        about.is_some() && about == id
    }))
}

/// What one answer says. `None` for a kind of answer this version does
/// not know, and for one that says nothing in words: only a review that
/// asks for changes says something without any.
fn reply(ask: &Value, answer: &Value) -> Option<GuildTaskReply> {
    let said = |name| text(answer, name);
    let (replied, asked, said) = match answer.get("kind")?.as_str()? {
        "question" => {
            let asked = ask.get("body").map(|body| text(body, "text"));
            (GuildReplied::Answered, asked, said("text"))
        }
        "review" => {
            let replied = match answer.get("verdict")?.as_str()? {
                "approve" => GuildReplied::Accepted,
                "request_changes" => GuildReplied::ChangesAsked,
                _ => return None,
            };
            (replied, None, said("feedback"))
        }
        "routing" | "decision" => (GuildReplied::Noted, None, said("note")),
        _ => return None,
    };
    let worded = !said.trim().is_empty() || replied == GuildReplied::ChangesAsked;
    worded.then_some(GuildTaskReply {
        replied,
        asked,
        said,
    })
}

/// What was answered about the work, the answer given first standing
/// first. Something asked that nobody answered says nothing.
fn replies(value: Option<&Value>) -> Vec<GuildTaskReply> {
    let mut replies: Vec<(_, GuildTaskReply)> = items(value)
        .filter_map(|ask| {
            let answer = part(ask, "answer")?;
            let at = ask.get("answered_at").filter(|at| at.is_string());
            let at = when(at.or_else(|| ask.get("created_at")));
            Some((at, reply(ask, answer)?))
        })
        .collect();
    replies.sort_by_key(|(at, _)| *at);
    replies.into_iter().map(|(_, reply)| reply).collect()
}

/// What `work` came to: its result, or why it failed. `put_out` adds
/// what a result put out besides its words.
fn outcome(work: &Value, put_out: bool) -> String {
    match (part(work, "result"), part(work, "failure")) {
        (Some(result), _) => {
            let summary = text(result, "summary");
            match result.get("output") {
                Some(output) if put_out && !output.is_null() => {
                    format!("{summary}\n\nOutput:\n{output}")
                }
                _ => summary,
            }
        }
        (None, Some(failure)) => {
            let (code, message) = (text(failure, "code"), text(failure, "message"));
            format!("Failed ({code}): {message}")
        }
        (None, None) => String::new(),
    }
}

/// The work this work follows or was split into, with its result or why
/// it failed.
fn related(value: Option<&Value>) -> Vec<GuildRelatedWork> {
    let works = items(value).filter(|work| work.is_object());
    let works = works.map(|work| GuildRelatedWork {
        label: text(work, "key"),
        title: text(work, "title"),
        state: text(work, "status"),
        outcome: outcome(work, true),
    });
    works.collect()
}

/// How earlier attempts at the work ended, the first made standing
/// first: the words of what each handed in, why it failed, and what was
/// written on giving it up.
fn attempts(value: Option<&Value>) -> Vec<GuildAttempt> {
    let mut runs: Vec<&Value> = items(value).filter(|run| run.is_object()).collect();
    // Guild numbers the times a work item was taken.
    runs.sort_by_key(|run| run.get("fence").and_then(Value::as_u64));
    let attempts = runs.into_iter().map(|run| GuildAttempt {
        state: text(run, "state"),
        outcome: outcome(run, false),
        note: text(run, "note"),
    });
    attempts.collect()
}

/// What the work comes with, by reference: its own, then what it has
/// from the project and from the work above it. None is opened here.
fn resources(item: &Value, said: &Value) -> Vec<GuildResource> {
    let read = |value: Option<&Value>, inherited: bool| {
        let named = items(value).filter(|resource| !text(resource, "uri").trim().is_empty());
        let named = named.map(move |resource| GuildResource {
            kind: text(resource, "kind"),
            name: text(resource, "name"),
            address: text(resource, "uri"),
            version: text(resource, "version"),
            inherited,
        });
        named.collect::<Vec<_>>()
    };
    let mut resources = read(item.get("resources"), false);
    resources.extend(read(said.get("inherited_resources"), true));
    resources
}

/// The values a work item asks for with its result, each as Guild lists
/// it. Nothing is judged here: an entry that is no entry reads as one
/// without a name, and whether a list can be answered is decided where
/// it is used.
pub(super) fn wanted(item: &Value) -> Vec<GuildWantedValue> {
    let entries = match item.get("expected_values") {
        None | Some(Value::Null) => &[][..],
        Some(Value::Array(entries)) => entries.as_slice(),
        Some(other) => std::slice::from_ref(other),
    };
    let one = |entry: &Value| GuildWantedValue {
        name: text(entry, "name"),
        kind: match entry.get("type").and_then(Value::as_str) {
            Some("number") => GuildValueKind::Number,
            Some("text") => GuildValueKind::Text,
            Some("boolean") => GuildValueKind::Boolean,
            Some("choice") => GuildValueKind::Choice,
            other => GuildValueKind::Other(other.unwrap_or_default().to_owned()),
        },
        choices: texts(entry.get("choices")),
        required: entry.get("required").and_then(Value::as_bool) == Some(true),
        description: text(entry, "description"),
    };
    entries.iter().map(one).collect()
}

/// The task in what Guild said when it gave the work. `None` when what
/// it said names no work item.
pub(super) fn read(said: &Value) -> Option<GuildTask> {
    let item = part(said, "work_item")?;
    let input = match item.get("input") {
        None | Some(Value::Null) => None,
        Some(Value::String(input)) => Some(input.clone()),
        Some(input) => Some(input.to_string()),
    };
    Some(GuildTask {
        originator: None,
        open_question: None,
        title: text(item, "title"),
        goal: text(item, "goal"),
        wanted: wanted(item),
        acceptance: texts(item.get("acceptance_criteria")),
        department: part(said, "department")
            .map(|department| text(department, "instructions"))
            .unwrap_or_default(),
        input,
        resources: resources(item, said),
        related: related(said.get("related")),
        comments: written(items(said.get("comments"))),
        attempts: attempts(said.get("earlier_runs")),
        replies: replies(said.get("asks")),
        messages: messages(said.get("guidance"), item),
    })
}

#[cfg(test)]
#[path = "task_tests.rs"]
mod tests;
