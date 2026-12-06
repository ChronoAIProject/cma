//! Forum-topic request shapes and response facts; service consent stays with the caller.
use crate::Error;
use serde_json::{json, Value};

#[derive(Clone, Copy)]
pub enum Mutation<'a> {
    Close,
    Reopen,
    Rename { name: &'a str },
}

/// General is proven from the retained native forum envelope, never a missing ID alone.
pub enum Scope {
    Numbered(String),
    General,
}
pub struct CreatedTopic {
    pub id: String,
    pub name: String,
}
impl Scope {
    pub fn id(&self) -> &str {
        match self {
            Self::Numbered(id) => id,
            Self::General => "1",
        }
    }
}

pub fn parse_created_topic(value: &Value, name: &str) -> Result<CreatedTopic, Error> {
    let id = value["message_thread_id"]
        .as_i64()
        .filter(|id| *id > 1)
        .ok_or(Error::Unconfirmed)?
        .to_string();
    if value["name"] != name || !value["icon_color"].is_u64() {
        return Err(Error::Unconfirmed);
    }
    Ok(CreatedTopic {
        id,
        name: name.into(),
    })
}

pub fn validate_forum(value: &Value, chat: &str) -> Result<(), Error> {
    if value["id"].as_i64().map(|v| v.to_string()).as_deref() != Some(chat)
        || value["type"] != "supergroup"
        || value["is_forum"] != true
    {
        return Err(Error::Rejected);
    }
    Ok(())
}

pub fn validate_topic_member(value: &Value, bot: &str) -> Result<(), Error> {
    if value["user"]["id"]
        .as_i64()
        .map(|v| v.to_string())
        .as_deref()
        != Some(bot)
        || value["user"]["is_bot"] != true
        || !(value["status"] == "creator"
            || (value["status"] == "administrator" && value["can_manage_topics"] == true))
    {
        return Err(Error::Rejected);
    }
    Ok(())
}

/// `Rename` names have already passed the caller's public-contract validation.
pub fn mutation_request(
    chat: &str,
    topic: &Scope,
    action: Mutation<'_>,
) -> Result<(&'static str, Value), Error> {
    if !valid_chat(chat) || matches!(topic, Scope::Numbered(id) if !valid_topic(id)) {
        return Err(Error::Rejected);
    }
    let mut body = json!({"chat_id":chat});
    if let Scope::Numbered(id) = topic {
        body["message_thread_id"] = json!(id.parse::<i64>().map_err(|_| Error::Rejected)?);
    }
    let method = match (action, topic) {
        (Mutation::Close, Scope::General) => "closeGeneralForumTopic",
        (Mutation::Reopen, Scope::General) => "reopenGeneralForumTopic",
        (Mutation::Close, Scope::Numbered(_)) => "closeForumTopic",
        (Mutation::Reopen, Scope::Numbered(_)) => "reopenForumTopic",
        (Mutation::Rename { name }, scope) => {
            body["name"] = json!(name);
            match scope {
                Scope::General => "editGeneralForumTopic",
                Scope::Numbered(_) => "editForumTopic",
            }
        }
    };
    Ok((method, body))
}

pub fn valid_chat(chat: &str) -> bool {
    chat.parse::<i64>()
        .is_ok_and(|id| id < 0 && id.to_string() == chat)
}
pub fn valid_topic(topic: &str) -> bool {
    // General is topic 1 and has distinct Bot API operations. Never infer it from no topic.
    topic
        .parse::<i64>()
        .is_ok_and(|id| id > 1 && id.to_string() == topic)
}
