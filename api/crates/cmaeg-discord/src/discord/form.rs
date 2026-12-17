//! Native modal schemas and opaque controls; business identifiers stay on the card.
use cmaeg_core::message::{Block, FormField, FormFieldKind, OptionStyle, OutboundMessage};
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidForm;

pub fn schema(message: &OutboundMessage) -> Result<(usize, &str, &[FormField]), InvalidForm> {
    message.validate().map_err(|_| InvalidForm)?;
    if message.reply_to.is_some()
        || message.whatsapp_template.is_some()
        || !message.native_attachments.is_empty()
    {
        return Err(InvalidForm);
    }
    let mut found = None;
    for (index, block) in message.blocks.iter().enumerate() {
        match block {
            Block::Form { id, fields } if found.is_none() && fields.len() <= 5 => {
                let mut ids = BTreeSet::new();
                for field in fields {
                    if !ids.insert(&field.id) || field.label.chars().count() > 45 {
                        return Err(InvalidForm);
                    }
                    if let FormFieldKind::Choice { options } = &field.kind {
                        let mut ids = BTreeSet::new();
                        if options.is_empty()
                            || options.len() > 20
                            || options.iter().filter(|option| option.selected).count() > 1
                            || options.iter().any(|option| {
                                option.id.is_empty()
                                    || option.id.len() > 512
                                    || !ids.insert(&option.id)
                                    || option.label.is_empty()
                                    || option.label.chars().count() > 100
                                    || option.style != OptionStyle::Default
                            })
                        {
                            return Err(InvalidForm);
                        }
                    }
                }
                found = Some((index, id.as_str(), fields.as_slice()));
            }
            Block::Form { .. } | Block::Buttons { .. } | Block::Choice { .. } => {
                return Err(InvalidForm)
            }
            _ => {}
        }
    }
    found.ok_or(InvalidForm)
}
pub fn locator(id: &str, revision: u64, prefix: &str, attempt: &str) -> String {
    format!("{prefix}:{}:{revision}:{attempt}", id.replace('-', ""))
}
pub fn button(message: &OutboundMessage, id: &str, revision: u64) -> Result<Value, InvalidForm> {
    let (block, _, _) = schema(message)?;
    Ok(
        json!([{"type":1,"components":[{"type":2,"style":1,"label":"Open form",
        "custom_id":locator(id,revision,"cdf1",&block.to_string())}]}]),
    )
}
pub fn modal(
    message: &OutboundMessage,
    id: &str,
    revision: u64,
    interaction: &str,
) -> Result<Value, InvalidForm> {
    let (_, _, fields) = schema(message)?;
    let components: Vec<_> = fields.iter().enumerate().map(|(index, field)| {
        let mut child = match &field.kind {
            FormFieldKind::Text {} => json!({"type":4,"style":2,"max_length":1000}),
            FormFieldKind::Number {} => json!({"type":4,"style":1,"max_length":64,"placeholder":"Number (e.g. 12.5)"}),
            FormFieldKind::Date {} => json!({"type":4,"style":1,"max_length":10,"placeholder":"Date (YYYY-MM-DD)"}),
            FormFieldKind::Choice { options } => json!({"type":3,"min_values":if field.required {1} else {0},"max_values":1,
                "options": options.iter().enumerate().map(|(i,o)| json!({"label":o.label,"value":i.to_string(),"default":o.selected})).collect::<Vec<_>>() }),
        };
        child["custom_id"] = format!("f{index}").into();
        child["required"] = field.required.into();
        json!({"type":18,"label":field.label,"component":child})
    }).collect();
    Ok(
        json!({"type":9,"data":{"custom_id":locator(id,revision,"cdm1",interaction),"title":"Complete form","components":components}}),
    )
}
/// Number/date semantics are preserved with validated text, never a claimed widget.
pub fn report(message: &OutboundMessage, report: &mut cmaeg_core::message::RenderingReport) {
    let Ok((index, _, fields)) = schema(message) else {
        return;
    };
    let text_values = fields.iter().any(|field| {
        matches!(
            field.kind,
            FormFieldKind::Number {} | FormFieldKind::Date {}
        )
    });
    for block in &mut report.blocks {
        if block.index as usize == index {
            block.outcome = if text_values {
                cmaeg_core::message::BlockRenderingOutcome::Degraded {
                    how: "discord_modal_number_date_validated_text".into(),
                }
            } else {
                cmaeg_core::message::BlockRenderingOutcome::Exact
            };
        }
    }
    report.outcome = if report.blocks.iter().any(|block| {
        !matches!(
            block.outcome,
            cmaeg_core::message::BlockRenderingOutcome::Exact
        )
    }) {
        cmaeg_core::message::RenderingOutcome::Degraded
    } else {
        cmaeg_core::message::RenderingOutcome::Rendered
    };
}
