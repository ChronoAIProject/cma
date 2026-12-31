use cma_conversation_domain::task_template::{
    compile_task_template, task_template_field, task_template_kind, task_template_schema,
    TaskTemplateField, TaskTemplateKind,
};
use std::collections::BTreeMap;

#[test]
fn task_template_version_precedes_template_identity() {
    use TaskTemplateKind::*;
    for (id, v1, v2) in [
        ("research", Research, ResearchStructured),
        ("spreadsheet", Spreadsheet, Spreadsheet),
        ("document", Document, Document),
        ("website", Website, Website),
        ("code", Code, CodeStructured),
    ] {
        assert_eq!(task_template_kind(id, 1), v1);
        assert_eq!(task_template_kind(id, 2), v2);
    }
    assert_eq!(task_template_kind("website", 3), WebsiteStandalone);
    for id in ["research", "unknown"] {
        assert_eq!(
            task_template_kind(id, 3),
            TaskTemplateKind::UnsupportedVersion
        );
    }
    assert_eq!(
        task_template_kind("unknown", 2),
        TaskTemplateKind::UnknownTemplate
    );
    let fields = BTreeMap::new();
    assert_eq!(
        compile_task_template("unknown", 3, &fields, 0)
            .unwrap_err()
            .code,
        "task_template_version_unsupported"
    );
    assert_eq!(
        compile_task_template("unknown", 2, &fields, 0)
            .unwrap_err()
            .code,
        "task_template_id_unknown"
    );
}

#[test]
fn template_fields_preserve_refusal_order_and_utf8_bounds() {
    use TaskTemplateField::{Accepted, Missing, Placeholder, TooLarge};
    assert_eq!(task_template_field("", "", 0), Missing);
    assert_eq!(task_template_field("[topic]", "[topic]", 0), Placeholder);
    assert_eq!(task_template_field("é", "[topic]", 1), TooLarge);
    assert_eq!(task_template_field("é", "[topic]", 2), Accepted);

    let fields = BTreeMap::from([("topic".to_owned(), "é".to_owned())]);
    let expected = "Research é and summarize the key findings, with links to sources.";
    assert_eq!(
        compile_task_template("research", 1, &fields, expected.len()).unwrap(),
        expected
    );
    assert_eq!(
        compile_task_template("research", 1, &fields, expected.len() - 1)
            .unwrap_err()
            .code,
        "task_template_message_too_large"
    );
}

#[test]
fn code_template_adds_only_missing_terminal_punctuation() {
    for (behavior, expected) in [
        ("build", "build."),
        ("build.", "build."),
        ("build!", "build!"),
        ("build?", "build?"),
        ("build。", "build。"),
        ("build！", "build！"),
        ("build？ ", "build？"),
        ("build;", "build;."),
    ] {
        let fields = BTreeMap::from([
            ("language".to_owned(), "Rust".to_owned()),
            ("behavior".to_owned(), behavior.to_owned()),
        ]);
        assert_eq!(
            compile_task_template("code", 2, &fields, 256).unwrap(),
            format!("Write a Rust script for the following task:\n\n{expected}"),
        );
    }
}

#[test]
fn template_schema_checks_keys_before_required_values() {
    assert_eq!(
        task_template_schema(TaskTemplateKind::Document),
        &[
            ("type", "[type of document]"),
            ("subject", "[subject]"),
            ("audience", "[audience]")
        ]
    );
    let mut fields = BTreeMap::from([("unknown".to_owned(), "value".to_owned())]);
    let error = compile_task_template("document", 1, &fields, 256).unwrap_err();
    assert_eq!(error.code, "task_template_field_unknown");
    assert_eq!(error.field, None);

    fields.clear();
    let error = compile_task_template("document", 1, &fields, 256).unwrap_err();
    assert_eq!(error.code, "task_template_field_required");
    assert_eq!(error.field, Some("type"));

    fields.insert("type".to_owned(), "brief".to_owned());
    let error = compile_task_template("document", 1, &fields, 256).unwrap_err();
    assert_eq!(error.field, Some("subject"));
}
