//! Static button/list reply facts; Flow callbacks remain application-owned.
use super::webhook;
use cmaeg_core::channel::whatsapp::valid_message_id;
use serde_json::Value;

pub fn extract_control(raw: &Value) -> Result<webhook::Content, webhook::Error> {
    let interactive = &raw["interactive"];
    let kind = interactive["type"]
        .as_str()
        .ok_or(webhook::Error::Message)?;
    let prefix = match kind {
        "button_reply" if interactive.get("list_reply").is_none() => "cw1b:",
        "list_reply" if interactive.get("button_reply").is_none() => "cw1l:",
        _ => return Err(webhook::Error::Message),
    };
    let locator = interactive[kind]["id"]
        .as_str()
        .filter(|id| id.starts_with(prefix) && id.len() <= 64 && !id.chars().any(char::is_control))
        .ok_or(webhook::Error::Message)?;
    let context = raw["context"]["id"]
        .as_str()
        .filter(|id| valid_message_id(id))
        .ok_or(webhook::Error::Message)?;
    // Foreign controls are explicitly refused. Titles never become action values;
    // context.from is a phone address, not the metadata phone-number resource ID.
    Ok(webhook::Content::Control {
        locator: locator.into(),
        context: context.into(),
    })
}
