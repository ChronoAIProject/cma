//! Convert validated protocol values to borrowed display inputs.
use crate::tools::Capabilities;
use cmaeg_core::message::{self, OutboundMessage, RenderingReport};
use cmaeg_delivery::render::model;

pub(super) fn capabilities(value: &Capabilities) -> model::Capabilities<'_> {
    model::Capabilities {
        buttons: &value.buttons,
        max_text_chars: value.max_text_chars,
    }
}

pub(super) fn platform(value: cmaeg_core::channel::Platform) -> model::Platform {
    use cmaeg_core::channel::Platform;
    match value {
        Platform::Discord => model::Platform::Discord,
        Platform::Lark => model::Platform::Lark,
        Platform::Feishu => model::Platform::Feishu,
        _ => model::Platform::Other,
    }
}

fn options(values: &[message::ChoiceOption]) -> Vec<model::ChoiceOption<'_>> {
    values
        .iter()
        .map(|option| model::ChoiceOption {
            label: &option.label,
        })
        .collect()
}

pub(super) fn message(value: &OutboundMessage) -> model::Message<'_> {
    model::Message {
        text: value.text.as_deref(),
        has_native_attachments: !value.native_attachments.is_empty(),
        has_whatsapp_template: value.whatsapp_template.is_some(),
        blocks: value
            .blocks
            .iter()
            .map(|block| match block {
                message::Block::Text { text } => model::Block::Text { text },
                message::Block::Card {
                    title,
                    body,
                    fields,
                    image,
                } => model::Block::Card {
                    title,
                    body: body.as_deref(),
                    fields: fields
                        .iter()
                        .map(|field| model::Field {
                            label: &field.label,
                            value: &field.value,
                        })
                        .collect(),
                    image: image.as_deref(),
                },
                message::Block::Buttons {
                    options: values, ..
                } => model::Block::Buttons {
                    options: options(values),
                },
                message::Block::Choice {
                    prompt,
                    options: values,
                    multi,
                    ..
                } => model::Block::Choice {
                    prompt,
                    options: options(values),
                    multi: *multi,
                },
                message::Block::Form { fields, .. } => model::Block::Form {
                    fields: fields
                        .iter()
                        .map(|field| model::FormField {
                            label: &field.label,
                            required: field.required,
                        })
                        .collect(),
                },
                message::Block::Attachment {
                    reference, caption, ..
                } => model::Block::Attachment {
                    reference,
                    caption: caption.as_deref(),
                },
                message::Block::Link { url, label } => model::Block::Link {
                    url,
                    label: label.as_deref(),
                },
            })
            .collect(),
    }
}

pub(super) fn result<T>((value, report): (T, model::RenderingReport)) -> (T, RenderingReport) {
    (
        value,
        RenderingReport {
            outcome: match report.outcome {
                model::RenderingOutcome::Rendered => message::RenderingOutcome::Rendered,
                model::RenderingOutcome::Degraded => message::RenderingOutcome::Degraded,
            },
            blocks: report
                .blocks
                .into_iter()
                .map(|block| message::BlockRendering {
                    index: block.index,
                    outcome: match block.outcome {
                        model::BlockRenderingOutcome::Exact => {
                            message::BlockRenderingOutcome::Exact
                        }
                        model::BlockRenderingOutcome::Degraded { how } => {
                            message::BlockRenderingOutcome::Degraded { how }
                        }
                    },
                })
                .collect(),
        },
    )
}
