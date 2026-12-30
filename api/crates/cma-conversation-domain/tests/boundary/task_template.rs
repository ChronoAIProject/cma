use cma_conversation_domain::task_template::{
    compile_task_template, task_template_field, task_template_kind, TaskTemplateField,
    TaskTemplateKind,
};
use std::collections::BTreeMap;

#[test]
fn task_template_version_precedes_template_identity() {
    use TaskTemplateKind::{Code, Document, Research, Spreadsheet, Website};
    for (id, kind) in [
        ("research", Research),
        ("spreadsheet", Spreadsheet),
        ("document", Document),
        ("website", Website),
        ("code", Code),
    ] {
        assert_eq!(task_template_kind(id, 1), kind);
        assert_eq!(task_template_kind(id, 2), kind);
    }
    assert_eq!(task_template_kind("website", 3), Website);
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
