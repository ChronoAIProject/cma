//! JSON 2.0 card construction with bounded opaque action locators.
use super::protocol::Error;
use cmaeg_core::message::{
    Block, BlockRendering, BlockRenderingOutcome, OptionStyle, OutboundMessage, RenderingOutcome,
    RenderingReport,
};
use serde_json::{json, Value};

/// The card is bounded before any durable write or platform send.
pub fn render(
    message: &OutboundMessage,
    id: &str,
    revision: u64,
) -> Result<(Value, RenderingReport), Error> {
    render_with_forms(message, id, revision, false)
}
pub fn render_form(
    message: &OutboundMessage,
    id: &str,
    revision: u64,
) -> Result<(Value, RenderingReport), Error> {
    render_with_forms(message, id, revision, true)
}
pub fn render_with_forms(
    message: &OutboundMessage,
    id: &str,
    revision: u64,
    native_forms: bool,
) -> Result<(Value, RenderingReport), Error> {
    if message.whatsapp_template.is_some()
        || !message.native_attachments.is_empty()
        || message.thread_reply
        || revision == 0
    {
        return Err(Error::Invalid);
    }
    let mut elements = Vec::new();
    let mut report = RenderingReport {
        outcome: RenderingOutcome::Rendered,
        blocks: vec![],
    };
    let mut action = 0;
    let mut text_chars = 0;
    if let Some(text) = &message.text {
        add_text(&mut elements, text, &mut text_chars);
    }
    for (index, block) in message.blocks.iter().enumerate() {
        let mut degraded = None;
        match block {
            Block::Text { text } => add_text(&mut elements, text, &mut text_chars),
            Block::Card {
                title,
                body,
                fields,
                image,
            } => {
                add_text(&mut elements, title, &mut text_chars);
                if let Some(body) = body {
                    add_text(&mut elements, body, &mut text_chars);
                }
                for field in fields {
                    add_text(
                        &mut elements,
                        &format!("{}: {}", field.label, field.value),
                        &mut text_chars,
                    );
                }
                if let Some(url) = image {
                    text_chars += "Open image".chars().count();
                    elements.push(link(url, "Open image"));
                    degraded = Some("image_link");
                }
            }
            Block::Buttons { options, .. } | Block::Choice { options, .. } => {
                if let Block::Choice { prompt, .. } = block {
                    add_text(&mut elements, prompt, &mut text_chars);
                }
                for option in options {
                    let label = format!(
                        "{}{}",
                        if option.selected { "✓ " } else { "" },
                        option.label
                    );
                    text_chars += label.chars().count();
                    let style = match option.style {
                        OptionStyle::Default => "default",
                        OptionStyle::Primary => "primary",
                        OptionStyle::Danger => "danger",
                    };
                    elements.push(json!({"tag":"button","type":style,
                    "text":{"tag":"plain_text","content":label},
                    "behaviors":[{"type":"callback","value":{
                        "cma_action":format!("cl1:{}:{revision}:{action}", id.replace('-', ""))
                    }}]}));
                    action += 1;
                }
            }
            Block::Link { url, label } => {
                let label = label.as_deref().unwrap_or("Open link");
                text_chars += label.chars().count();
                elements.push(link(url, label));
            }
            Block::Form { fields, .. } => {
                if native_forms {
                    let (form, count) = super::forms::render(message, id, revision)?;
                    elements.push(form);
                    text_chars += count;
                    action += 1;
                } else {
                    for field in fields {
                        add_text(
                            &mut elements,
                            &format!(
                                "{}:{}",
                                field.label,
                                if field.required { " (required)" } else { "" }
                            ),
                            &mut text_chars,
                        );
                    }
                    degraded = Some("plain_text_form");
                }
            }
            Block::Attachment {
                reference, caption, ..
            } => {
                if let Some(caption) = caption {
                    add_text(&mut elements, caption, &mut text_chars);
                }
                add_text(&mut elements, reference, &mut text_chars);
                degraded = Some("link_text");
            }
        }
        let outcome = if let Some(how) = degraded {
            report.outcome = RenderingOutcome::Degraded;
            BlockRenderingOutcome::Degraded { how: how.into() }
        } else {
            BlockRenderingOutcome::Exact
        };
        report.blocks.push(BlockRendering {
            index: index as u16,
            outcome,
        });
    }
    if elements.is_empty() {
        add_text(&mut elements, "Choose an option", &mut text_chars);
    }
    if elements.len() > 100 || action > 100 || text_chars > 4000 {
        return Err(Error::Invalid);
    }
    let card = json!({"schema":"2.0","config":{"update_multi":true},"body":{"elements":elements}});
    if serde_json::to_vec(&card).map_err(|_| Error::Invalid)?.len() > 28 * 1024 {
        return Err(Error::Invalid);
    }
    Ok((card, report))
}

fn add_text(elements: &mut Vec<Value>, text: &str, count: &mut usize) {
    if !text.is_empty() {
        *count += text.chars().count();
        elements.push(json!({"tag":"div","text":{"tag":"plain_text","content":text}}));
    }
}
fn link(url: &str, label: &str) -> Value {
    json!({"tag":"button","text":{"tag":"plain_text","content":label},
        "behaviors":[{"type":"open_url","default_url":url}]})
}

pub fn render_native(
    message: &OutboundMessage,
    id: &str,
    revision: u64,
    form: bool,
) -> Result<(Value, RenderingReport), Error> {
    if message.reply_to.is_some() || message.native_media_update.is_some() {
        return Err(Error::Invalid);
    }
    // Only the caller's retained native thread can authorize this flag. Relay
    // renderers retain their existing no-thread contract.
    let mut wire = message.clone();
    wire.thread_reply = false;
    if form {
        super::forms::schema(&wire)?;
    }
    let (mut value, report) = if form {
        render_form(&wire, id, revision)
    } else {
        render(&wire, id, revision)
    }?;
    fn replace(value: &mut Value) {
        match value {
            Value::Object(values) => {
                if let Some(Value::String(locator)) = values.get_mut("cma_action") {
                    if let Some(rest) = locator.strip_prefix("clf1:") {
                        *locator = format!("cnlf1:{rest}");
                    } else if let Some(rest) = locator.strip_prefix("cl1:") {
                        *locator = format!("cnl1:{rest}");
                    }
                }
                for item in values.values_mut() {
                    replace(item);
                }
            }
            Value::Array(values) => {
                for item in values {
                    replace(item);
                }
            }
            _ => {}
        }
    }
    replace(&mut value);
    if serde_json::to_vec(&value)
        .map_err(|_| Error::Invalid)?
        .len()
        > 28 * 1024
    {
        return Err(Error::Invalid);
    }
    Ok((value, report))
}

#[cfg(test)]
#[path = "controls_tests.rs"]
mod tests;
