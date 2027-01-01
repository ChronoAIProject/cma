use agent_client_protocol_schema::v1::ToolCallUpdateFields;
use cma_sandbox_contract::tool_diff::{
    diff_append, diff_line, diff_report_mode, diff_total_lines, reported_diffs, DiffLineChange,
    DiffLineCounts, DiffReportMode, FileDiffCounts,
};

#[test]
fn diff_text_uses_the_maximum_complete_utf8_prefix() {
    let unicode = "a🪴z";
    let fit = diff_append(unicode.as_bytes(), 16_379);
    assert_eq!(fit.bytes, 5);
    assert!(fit.truncated);
    let partial = diff_append(unicode.as_bytes(), 16_382);
    assert_eq!(partial.bytes, 1);
    assert!(partial.truncated);
    let complete = diff_append(unicode.as_bytes(), 16_378);
    assert_eq!(complete.bytes, 6);
    assert!(!complete.truncated);
    assert_eq!(diff_append(unicode.as_bytes(), 16_385).bytes, 0);
}

#[test]
fn line_counts_follow_the_observed_change_or_refuse_overflow() {
    let original = DiffLineCounts {
        added: 3,
        removed: 7,
    };
    let insertion = diff_line(original, DiffLineChange::Add).unwrap();
    let deletion = diff_line(original, DiffLineChange::Remove).unwrap();
    let same = diff_line(original, DiffLineChange::Same).unwrap();
    assert_eq!((insertion.added, insertion.removed), (4, 7));
    assert_eq!((deletion.added, deletion.removed), (3, 8));
    assert_eq!((same.added, same.removed), (3, 7));
    assert!(diff_line(
        DiffLineCounts {
            added: u64::MAX,
            removed: 7
        },
        DiffLineChange::Add
    )
    .is_none());
}

fn file(exact: bool, added: u64, removed: u64) -> ((), FileDiffCounts) {
    (
        (),
        FileDiffCounts {
            exact,
            lines: DiffLineCounts { added, removed },
        },
    )
}

#[test]
fn file_stats_are_exact_only_when_every_file_finished_before_its_cutoff() {
    assert!(matches!(diff_report_mode::<()>(&[]), DiffReportMode::Empty));
    assert!(matches!(
        diff_report_mode(&[file(true, 3, 7)]),
        DiffReportMode::Exact
    ));
    assert!(matches!(
        diff_report_mode(&[file(true, 3, 7), file(false, 19, 1)]),
        DiffReportMode::Incomplete
    ));
}

#[test]
fn aggregate_counts_use_both_counters_and_refuse_overflow() {
    let totals = diff_total_lines(&[file(true, 3, 7), file(true, 19, 1)]).unwrap();
    assert_eq!((totals.added, totals.removed), (22, 8));
    let totals = diff_total_lines::<()>(&[]).unwrap();
    assert_eq!((totals.added, totals.removed), (0, 0));
    assert!(diff_total_lines(&[file(true, 0, u64::MAX), file(true, 1, 1)]).is_none());
}

#[test]
fn reported_diffs_ignore_other_content_and_keep_original_output_shape() {
    let content = serde_json::json!({"content":[
        {"type":"content","content":{"type":"text","text":"untouched"}},
        {"type":"diff","path":"example.txt","oldText":"one\ntwo\n","newText":"one\nthree\n"}
    ]});
    let fields: ToolCallUpdateFields = serde_json::from_value(content).unwrap();
    let content = fields.content.as_ref().unwrap();
    assert_eq!(reported_diffs(&content[..1]), None);
    let result = reported_diffs(content).unwrap();
    assert!(result.starts_with("File changes: 1 +1 −1\nFile: \"example.txt\" +1 −1\n"));
    assert!(result.contains("-two\n+three\n"));
}
