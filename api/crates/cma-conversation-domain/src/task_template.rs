//! Versioned recommended task inputs; compilation never executes inputs or fetches links.
use std::collections::BTreeMap;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("task_template_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskTemplateKind {
    Research,
    Spreadsheet,
    Document,
    Website,
    Code,
    UnsupportedVersion,
    UnknownTemplate,
}

// Rule — Versions 1 and 2 select a known template. Version 3 selects Website only.
#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures task_template_kind_rule(id, version, kind)))]
pub fn task_template_kind(id: &str, version: u32) -> TaskTemplateKind {
    if !(version == 1 || version == 2 || (version == 3 && id == "website")) {
        return TaskTemplateKind::UnsupportedVersion;
    }
    if id == "research" {
        TaskTemplateKind::Research
    } else if id == "spreadsheet" {
        TaskTemplateKind::Spreadsheet
    } else if id == "document" {
        TaskTemplateKind::Document
    } else if id == "website" {
        TaskTemplateKind::Website
    } else if id == "code" {
        TaskTemplateKind::Code
    } else {
        TaskTemplateKind::UnknownTemplate
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskTemplateField {
    Missing,
    Placeholder,
    TooLarge,
    Accepted,
}

// Rule — Refuse an empty field before a placeholder, and a placeholder before the UTF-8 byte limit.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures task_template_field_rule(value, placeholder, limit, result)))]
pub fn task_template_field(value: &str, placeholder: &str, limit: usize) -> TaskTemplateField {
    if value.is_empty() {
        TaskTemplateField::Missing
    } else if value == placeholder {
        TaskTemplateField::Placeholder
    } else if value.as_bytes().len() > limit {
        TaskTemplateField::TooLarge
    } else {
        TaskTemplateField::Accepted
    }
}

// Rule — A rendered task must fit the supplied UTF-8 byte budget, including its template text.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures task_template_message_limit_rule(message, limit, fits)))]
pub fn task_template_message_fits(message: &str, limit: usize) -> bool {
    message.as_bytes().len() <= limit
}

// Rule — Append a period to the version 2 code request only when the supplied ending has no terminal punctuation.
#[cfg_attr(verus_keep_ghost, verus_spec(needs => ensures task_template_code_period_rule(behavior, needs)))]
pub fn task_template_code_needs_period(behavior: &str) -> bool {
    let mut characters = behavior.chars();
    !matches!(
        characters.next_back(),
        Some('.' | '!' | '?' | '。' | '！' | '？')
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{code}")]
pub struct TaskTemplateError {
    pub code: &'static str,
    pub field: Option<&'static str>,
}

impl TaskTemplateError {
    pub fn new(code: &'static str, field: Option<&'static str>) -> Self {
        Self { code, field }
    }
}

pub fn compile_task_template(
    id: &str,
    version: u32,
    fields: &BTreeMap<String, String>,
    max_message_bytes: usize,
) -> Result<String, TaskTemplateError> {
    let error = |code| TaskTemplateError::new(code, None);
    let kind = task_template_kind(id, version);
    let required: &[(&str, &str)] = match kind {
        TaskTemplateKind::Research => &[("topic", "[topic]")],
        TaskTemplateKind::Spreadsheet => &[("link", "[link]")],
        TaskTemplateKind::Document => &[
            ("type", "[type of document]"),
            ("subject", "[subject]"),
            ("audience", "[audience]"),
        ],
        TaskTemplateKind::Website => &[("project", "[project]")],
        TaskTemplateKind::Code => &[("language", "[language]"), ("behavior", "[does what]")],
        TaskTemplateKind::UnsupportedVersion => {
            return Err(error("task_template_version_unsupported"))
        }
        TaskTemplateKind::UnknownTemplate => return Err(error("task_template_id_unknown")),
    };
    if fields
        .keys()
        .any(|key| !required.iter().any(|(name, _)| key == name))
    {
        return Err(error("task_template_field_unknown"));
    }
    for &(name, placeholder) in required {
        let value = fields
            .get(name)
            .map(|value| value.trim())
            .unwrap_or_default();
        match task_template_field(value, placeholder, max_message_bytes) {
            TaskTemplateField::Missing => {
                return Err(TaskTemplateError::new(
                    "task_template_field_required",
                    Some(name),
                ))
            }
            TaskTemplateField::Placeholder => {
                return Err(TaskTemplateError::new(
                    "task_template_field_placeholder",
                    Some(name),
                ))
            }
            TaskTemplateField::TooLarge => return Err(error("task_template_message_too_large")),
            TaskTemplateField::Accepted => {}
        }
    }
    let value = |name: &str| fields[name].trim();
    let message = match id {
        "research" if version == 2 => format!(
            "Research the following topic:\n\n{}\n\nSummarize the key findings, with links to sources.",
            value("topic")
        ),
        "code" if version == 2 => {
            let behavior = value("behavior");
            let punctuation = if task_template_code_needs_period(behavior) {
                "."
            } else {
                ""
            };
            format!("Write a {} script for the following task:\n\n{behavior}{punctuation}", value("language"))
        }
        "research" => format!(
            "Research {} and summarize the key findings, with links to sources.",
            value("topic")
        ),
        "spreadsheet" => format!(
            "Analyze the spreadsheet at {} and point out trends, outliers and what to do next.",
            value("link")
        ),
        "document" => format!(
            "Write a {} about {} for {}.",
            value("type"),
            value("subject"),
            value("audience")
        ),
        "website" if version == 3 => format!(
            "Build a one-page website for {}. Deliver a standalone index.html file that I can download and open directly in my browser.",
            value("project")
        ),
        "website" => format!(
            "Build a one-page website for {} and share a preview link.",
            value("project")
        ),
        "code" => format!(
            "Write a {} script that {}.",
            value("language"),
            value("behavior")
        ),
        _ => unreachable!("template id was validated"),
    };
    if !task_template_message_fits(&message, max_message_bytes) {
        return Err(error("task_template_message_too_large"));
    }
    Ok(message)
}
