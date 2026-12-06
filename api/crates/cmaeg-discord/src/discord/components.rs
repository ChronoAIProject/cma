//! Opaque Discord component locators and bounded action-row payloads.
use cmaeg_core::message::{Block, OptionStyle, OutboundMessage};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidComponents;

pub fn requested(message: &OutboundMessage) -> bool {
    message
        .blocks
        .iter()
        .any(|block| matches!(block, Block::Buttons { .. } | Block::Choice { .. }))
}
pub fn multiselect_requested(message: &OutboundMessage) -> bool {
    message
        .blocks
        .iter()
        .any(|block| matches!(block, Block::Choice { multi: true, .. }))
}
fn locator(id: &str, revision: u64, action: usize) -> String {
    format!("cd1:{}:{revision}:{action}", id.replace('-', ""))
}
/// At most five action rows; buttons are split into rows of five. A select
/// occupies one row. Neutral message bounds further limit selects to 20 options.
pub fn render(
    message: &OutboundMessage,
    id: &str,
    revision: u64,
) -> Result<Value, InvalidComponents> {
    message.validate().map_err(|_| InvalidComponents)?;
    if revision == 0
        || message.reply_to.is_some()
        || message.whatsapp_template.is_some()
        || message.clear_native_attachments
        || message.native_attachments.len() > cmaeg_core::message::MAX_NATIVE_ATTACHMENTS
        || (!message.native_attachments.is_empty()
            && message
                .blocks
                .iter()
                .any(|block| matches!(block, Block::Form { .. })))
    {
        return Err(InvalidComponents);
    }
    let mut rows = Vec::new();
    let mut action = 0;
    for block in &message.blocks {
        match block {
            Block::Buttons { options, .. } => {
                for group in options.chunks(5) {
                    let mut buttons = Vec::new();
                    for option in group {
                        let style = match option.style {
                            OptionStyle::Default => 2,
                            OptionStyle::Primary => 1,
                            OptionStyle::Danger => 4,
                        };
                        buttons.push(json!({"type":2,"style":style,"label":option.label,"custom_id":locator(id,revision,action)}));
                        action += 1;
                    }
                    rows.push(json!({"type":1,"components":buttons}));
                }
            }
            Block::Choice {
                options,
                prompt,
                multi,
                ..
            } => {
                if options.len() > 25
                    || (!multi && options.iter().filter(|o| o.selected).count() > 1)
                {
                    return Err(InvalidComponents);
                }
                let start = action;
                let maximum = if *multi { options.len() } else { 1 };
                let options: Vec<_> = options.iter().map(|option| {
                    let value = json!({"label":option.label,"value":action.to_string(),"default":option.selected});
                    action += 1; value
                }).collect();
                let placeholder: String = prompt.chars().take(100).collect();
                rows.push(json!({"type":1,"components":[{"type":3,"custom_id":locator(id,revision,start),"placeholder":placeholder,"min_values":if *multi { 0 } else { 1 },"max_values":maximum,"options":options}]}));
            }
            // These retain the ordinary text renderer's semantics; only controls
            // become components, so links do not introduce another callback kind.
            _ => {}
        }
    }
    if rows.is_empty() || rows.len() > 5 {
        return Err(InvalidComponents);
    }
    Ok(Value::Array(rows))
}
