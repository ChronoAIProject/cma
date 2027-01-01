use cma_sandbox_contract::tool_diff::DIFF_TEXT_LIMIT as LIMIT;
fn fields(values: serde_json::Value) -> crate::ToolCallUpdateFields {
    serde_json::from_value(serde_json::json!({"content":values})).unwrap()
}
#[test]
fn projects_added_updated_and_deleted_files_with_exact_line_counts() {
    let fields = fields(serde_json::json!([
        {"type":"diff","path":"/home/cma/app.js","oldText":"same\nold\n","newText":"same\nnew\nextra\n"},
        {"type":"diff","path":"/home/cma/new.txt","newText":"created\n"},
        {"type":"diff","path":"/home/cma/old.txt","oldText":"removed\n","newText":""}
    ]));
    let values = crate::reported_tool_text(&fields);
    let text = values[0].as_ref();
    assert!(text.starts_with("File changes: 3 +3 −2\n"));
    assert!(text.contains("File: \"/home/cma/app.js\" +2 −1\n"));
    assert!(text.contains("-old\n+new\n+extra\n"));
    assert!(text.contains("+created\n"));
    assert!(text.contains("-removed\n"));
}
#[test]
fn preserves_text_and_signals_bounded_diff_truncation() {
    let fields = fields(serde_json::json!([
        {"type":"content","content":{"type":"text","text":"original output"}},
        {"type":"diff","path":"/home/cma/large.txt","newText":"line\n".repeat(10000)}
    ]));
    let values = crate::reported_tool_text(&fields);
    assert!(values[0].starts_with("File changes: 1 +10000 −0"));
    assert!(values[0].len() > LIMIT && values[0].len() < LIMIT + 20);
    assert_eq!(values[1], "original output");
}
