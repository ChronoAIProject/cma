//! Normalize reported file diffs into the existing bounded textual output surface.
use agent_client_protocol_schema::v1::ToolCallContent;
use similar::{ChangeTag, TextDiff};
use std::fmt::Write as _;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("tool_diff_spec.rs");

struct BoundedText {
    text: String,
    truncated: bool,
}

impl std::fmt::Write for BoundedText {
    // formal: core — Append only the exact prefix that fits and signal truncation. | Formatting boundary | The writer applies the proved UTF-8 append plan to the original input and used length. | tool_diff::diff_append
    fn write_str(&mut self, value: &str) -> std::fmt::Result {
        let plan = diff_append(value.as_bytes(), self.text.len());
        self.text.push_str(&value[..plan.bytes]);
        if plan.truncated {
            self.truncated = true;
            Err(std::fmt::Error)
        } else {
            Ok(())
        }
    }
}

// formal: core — Render all selected file diffs with the original independent budget. | Diff library and clock | The diff producer and clock supply the file observations, and the proved mode selects the aggregate report. | tool_diff::diff_report_mode
pub fn reported_diffs(content: &[ToolCallContent]) -> Option<String> {
    reported_diffs_with_budget(content, || std::time::Duration::from_millis(50))
}

// formal: core — Report counts only from complete observations and retain every selected diff. | ACP, diff library, clock and formatted output | Map original library observations to the report mode and exact count rules and emit the fixed messages. | tool_diff::diff_report_mode
fn reported_diffs_with_budget(
    content: &[ToolCallContent],
    mut budget: impl FnMut() -> std::time::Duration,
) -> Option<String> {
    let diffs: Vec<_> = content
        .iter()
        .filter_map(|value| match value {
            ToolCallContent::Diff(diff) => Some(diff),
            _ => None,
        })
        .map(|value| {
            let deadline = std::time::Instant::now() + budget();
            let diff = TextDiff::configure()
                .deadline(deadline)
                .diff_lines(value.old_text.as_deref().unwrap_or(""), &value.new_text);
            let exact = std::time::Instant::now() < deadline;
            let mut lines = DiffLineCounts {
                added: 0,
                removed: 0,
            };
            for change in diff.iter_all_changes() {
                let change = match change.tag() {
                    ChangeTag::Insert => DiffLineChange::Add,
                    ChangeTag::Delete => DiffLineChange::Remove,
                    ChangeTag::Equal => DiffLineChange::Same,
                };
                lines = diff_line(lines, change).expect("diff line count fits u64");
            }
            let path = serde_json::to_string(&value.path.to_string_lossy())
                .expect("file path is serializable");
            ((path, diff), FileDiffCounts { lines, exact })
        })
        .collect();

    let mut output = BoundedText {
        text: String::new(),
        truncated: false,
    };
    match diff_report_mode(&diffs) {
        DiffReportMode::Empty => return None,
        DiffReportMode::Exact => {
            let totals = diff_total_lines(&diffs).expect("total diff line count fits u64");
            let _ = writeln!(
                output,
                "File changes: {} +{} −{}",
                diffs.len(),
                totals.added,
                totals.removed
            );
        }
        DiffReportMode::Incomplete => {
            let _ = writeln!(output, "File changes: {} counts unavailable", diffs.len());
        }
    }
    for ((path, _), counts) in &diffs {
        if counts.exact {
            let _ = writeln!(
                output,
                "File: {path} +{} −{}",
                counts.lines.added, counts.lines.removed
            );
        } else {
            let _ = writeln!(output, "File: {path} counts unavailable");
        }
    }
    for ((path, diff), _) in &diffs {
        let _ = write!(output, "{}", diff.unified_diff().header(path, path));
    }
    if output.truncated {
        output.text.push_str("\n[truncated]");
    }
    Some(output.text)
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DIFF_TEXT_LIMIT: usize = 16 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DiffAppend {
    pub bytes: usize,
    pub truncated: bool,
}

// Rule — Return the longest prefix within the remaining budget that ends on a UTF-8 boundary.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures diff_append_rule(input@, written, plan),
))]
pub fn diff_append(input: &[u8], written: usize) -> DiffAppend {
    let budget = DIFF_TEXT_LIMIT.saturating_sub(written);
    let max_end = input.len().min(budget);
    let mut end = max_end;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            input@.len() == input.len(),
            budget == diff_quota(written),
            max_end <= budget,
            max_end <= input.len(),
            max_end == budget || max_end == input.len(),
            end <= max_end <= input.len(),
            forall|n: int| end < n <= max_end ==> !diff_char_boundary(input@, n),
        decreases end
    ))]
    while end > 0 && end < input.len() && 0x80 <= input[end] && input[end] <= 0xBF {
        end -= 1;
    }
    DiffAppend {
        bytes: end,
        truncated: end < input.len(),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DiffLineCounts {
    pub added: u64,
    pub removed: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DiffLineChange {
    Add,
    Remove,
    Same,
}

// Rule — Count exactly the inserted or deleted line observed by the diff library.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures diff_line_rule(before, change, result),
))]
pub fn diff_line(before: DiffLineCounts, change: DiffLineChange) -> Option<DiffLineCounts> {
    let mut result = before;
    match change {
        DiffLineChange::Add => match before.added.checked_add(1) {
            Some(added) => result.added = added,
            None => return None,
        },
        DiffLineChange::Remove => match before.removed.checked_add(1) {
            Some(removed) => result.removed = removed,
            None => return None,
        },
        DiffLineChange::Same => {}
    }
    Some(result)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FileDiffCounts {
    pub lines: DiffLineCounts,
    pub exact: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DiffReportMode {
    Empty,
    Exact,
    Incomplete,
}

// Rule — Totals are publishable only if at least one diff exists and every observed count is exact.
#[cfg_attr(verus_keep_ghost, verus_spec(mode =>
    ensures diff_report_mode_rule(files@, mode),
))]
pub fn diff_report_mode<T>(files: &[(T, FileDiffCounts)]) -> DiffReportMode {
    if files.is_empty() {
        return DiffReportMode::Empty;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= files.len(),
            forall|n: int| 0 <= n < index ==> #[trigger] files@[n].1.exact,
        decreases files.len() - index
    ))]
    while index < files.len() {
        if !files[index].1.exact {
            return DiffReportMode::Incomplete;
        }
        index += 1;
    }
    DiffReportMode::Exact
}

// Rule — Total the two observed counters over the same file sequence, or refuse an overflowing sum.
#[cfg_attr(verus_keep_ghost, verus_spec(total =>
    ensures diff_total_lines_rule(files@, total),
))]
pub fn diff_total_lines<T>(files: &[(T, FileDiffCounts)]) -> Option<DiffLineCounts> {
    let mut total = DiffLineCounts {
        added: 0,
        removed: 0,
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= files.len(),
            (total.added as int, total.removed as int) == diff_counts_through(files@, index as int),
            forall|n: int| 0 <= n <= index ==> #[trigger] diff_counts_fit(files@, n),
        decreases files.len() - index
    ))]
    while index < files.len() {
        let lines = files[index].1.lines;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert((total.added as int + lines.added as int,
                total.removed as int + lines.removed as int)
                == diff_counts_through(files@, index as int + 1));
        }
        let Some(added) = total.added.checked_add(lines.added) else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!diff_counts_fit(files@, index as int + 1)); }
            return None;
        };
        let Some(removed) = total.removed.checked_add(lines.removed) else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!diff_counts_fit(files@, index as int + 1)); }
            return None;
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(diff_counts_fit(files@, index as int + 1));
        }
        total = DiffLineCounts { added, removed };
        index += 1;
    }
    Some(total)
}

#[cfg(test)]
mod budget_tests {
    use super::*;
    #[test]
    fn degraded_file_has_no_exact_totals_and_does_not_spend_the_next_files_budget() {
        let fields: agent_client_protocol_schema::v1::ToolCallUpdateFields =
            serde_json::from_value(serde_json::json!({"content":[
                {"type":"diff", "path":"first", "oldText":"a\nb\nc\n", "newText":"a\nx\nc\n"},
                {"type":"diff", "path":"second", "oldText":"before\n", "newText":"after\n"}
            ]}))
            .unwrap();
        let mut first = true;
        let text = reported_diffs_with_budget(fields.content.as_ref().unwrap(), || {
            if std::mem::take(&mut first) {
                std::time::Duration::ZERO
            } else {
                std::time::Duration::from_secs(1)
            }
        })
        .unwrap();
        assert!(text.starts_with("File changes: 2 counts unavailable\n"));
        assert!(text.contains("File: \"first\" counts unavailable\n"));
        assert!(text.contains("File: \"second\" +1 −1\n"));
        assert!(text.contains("-before\n+after\n"));
    }
}
