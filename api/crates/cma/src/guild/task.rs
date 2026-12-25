//! What Guild says a work item is, as the task an Agent is given. Field
//! names and values are Guild's `v1.0.0-draft.6`.
//!
//! Every word taken from it was written by the workspace's people or its
//! other agents. What Guild says of addresses, resources, skills,
//! guidance and earlier attempts is not read.
use layer2_core::guild_shares::work::{GuildRelatedWork, GuildReplied, GuildTask, GuildTaskReply};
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

/// What was said of the work, oldest first whatever order Guild gives.
fn comments(value: Option<&Value>) -> Vec<String> {
    let mut said: Vec<(&str, &str)> = items(value)
        .filter_map(|item| {
            let at = item.get("created_at").and_then(Value::as_str);
            Some((at.unwrap_or_default(), item.get("text")?.as_str()?))
        })
        .collect();
    said.sort_by_key(|(at, _)| *at);
    said.into_iter().map(|(_, text)| text.to_owned()).collect()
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
    let mut replies: Vec<(&str, GuildTaskReply)> = items(value)
        .filter_map(|ask| {
            let answer = part(ask, "answer")?;
            let at = ask.get("answered_at").and_then(Value::as_str);
            let at = at.or_else(|| ask.get("created_at")?.as_str());
            Some((at.unwrap_or_default(), reply(ask, answer)?))
        })
        .collect();
    replies.sort_by_key(|(at, _)| *at);
    replies.into_iter().map(|(_, reply)| reply).collect()
}

/// The work this work follows or was split into, with its result or why
/// it failed.
fn related(value: Option<&Value>) -> Vec<GuildRelatedWork> {
    let works = items(value).filter(|work| work.is_object());
    let works = works.map(|work| {
        let outcome = match (part(work, "result"), part(work, "failure")) {
            (Some(result), _) => {
                let summary = text(result, "summary");
                match result.get("output") {
                    None | Some(Value::Null) => summary,
                    Some(output) => format!("{summary}\n\nOutput:\n{output}"),
                }
            }
            (None, Some(failure)) => {
                let (code, message) = (text(failure, "code"), text(failure, "message"));
                format!("Failed ({code}): {message}")
            }
            (None, None) => String::new(),
        };
        GuildRelatedWork {
            label: text(work, "key"),
            title: text(work, "title"),
            state: text(work, "status"),
            outcome,
        }
    });
    works.collect()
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
        title: text(item, "title"),
        goal: text(item, "goal"),
        acceptance: texts(item.get("acceptance_criteria")),
        input,
        comments: comments(said.get("comments")),
        replies: replies(said.get("asks")),
        related: related(said.get("related")),
    })
}

#[cfg(test)]
#[path = "task_tests.rs"]
mod tests;
