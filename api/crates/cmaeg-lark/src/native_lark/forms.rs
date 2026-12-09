//! Native JSON 2.0 form schema and opaque control construction.
use super::protocol::Error;
use cmaeg_core::message::{Block, FormField, FormFieldKind, OptionStyle, OutboundMessage};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub fn requested(message: &OutboundMessage) -> bool {
    message
        .blocks
        .iter()
        .any(|block| matches!(block, Block::Form { .. }))
}
/// Native forms have one submit action and no independent button/choice actions.
pub fn schema(message: &OutboundMessage) -> Result<(usize, &str, &[FormField]), Error> {
    message.validate().map_err(|_| Error::Invalid)?;
    let mut form = None;
    for (index, block) in message.blocks.iter().enumerate() {
        match block {
            Block::Form { id, fields } if form.is_none() => {
                let mut names = BTreeSet::new();
                for field in fields {
                    if !names.insert(&field.id) {
                        return Err(Error::Invalid);
                    }
                    if let FormFieldKind::Choice { options } = &field.kind {
                        let mut ids = BTreeSet::new();
                        if options.is_empty()
                            || options.len() > 20
                            || options.iter().filter(|o| o.selected).count() > 1
                            || options.iter().any(|o| {
                                o.id.is_empty()
                                    || o.id.len() > 512
                                    || !ids.insert(&o.id)
                                    || o.label.is_empty()
                                    || o.label.len() > 200
                                    || o.style != OptionStyle::Default
                            })
                        {
                            return Err(Error::Invalid);
                        }
                    }
                }
                form = Some((index, id.as_str(), fields.as_slice()));
            }
            Block::Form { .. } | Block::Buttons { .. } | Block::Choice { .. } => {
                return Err(Error::Invalid)
            }
            _ => {}
        }
    }
    form.ok_or(Error::Invalid)
}

pub fn render(
    message: &OutboundMessage,
    card: &str,
    revision: u64,
) -> Result<(Value, usize), Error> {
    let (index, _, fields) = schema(message)?;
    let mut elements = Vec::new();
    let mut characters = "Submit".len();
    for (number, field) in fields.iter().enumerate() {
        characters += field.label.chars().count();
        elements.push(json!({"tag":"div","text":{"tag":"plain_text","content":field.label}}));
        let mut element = match &field.kind {
            FormFieldKind::Text {} => {
                json!({"tag":"input","input_type":"multiline_text","max_length":1000})
            }
            FormFieldKind::Number {} => {
                characters += "Enter a number".chars().count();
                json!({"tag":"input","input_type":"text","max_length":64,
                    "placeholder":{"tag":"plain_text","content":"Enter a number"}})
            }
            FormFieldKind::Date {} => json!({"tag":"date_picker"}),
            FormFieldKind::Choice { options } => {
                let choices: Vec<_> = options.iter().enumerate().map(|(i, option)| {
                    characters += option.label.chars().count();
                    json!({"text":{"tag":"plain_text","content":option.label},"value":i.to_string()})
                }).collect();
                let mut value = json!({"tag":"select_static","options":choices});
                if let Some(i) = options.iter().position(|option| option.selected) {
                    value["initial_option"] = i.to_string().into();
                }
                value
            }
        };
        element["name"] = format!("f{number}").into();
        element["required"] = field.required.into();
        elements.push(element);
    }
    elements.push(json!({"tag":"button","type":"primary","name":"submit",
        "text":{"tag":"plain_text","content":"Submit"},"form_action_type":"submit",
        "behaviors":[{"type":"callback","value":{"cma_action":format!("clf1:{}:{revision}:{index}",card.replace('-',""))}}]}));
    Ok((
        json!({"tag":"form","name":"form","elements":elements}),
        characters,
    ))
}

#[cfg(test)]
#[path = "forms_tests.rs"]
mod tests;
