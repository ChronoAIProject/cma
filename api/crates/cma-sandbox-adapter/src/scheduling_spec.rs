pub use parse::{
    summary_spans as check_scheduler_summary_spans, normalized_clause as check_normalized_clause,
    read_chars as check_scheduler_chars, first_marker, first_marker_rule, matches_chars,
    chars_match_at, trim_left as check_trim_left, trim_right as check_trim_right,
    digit_end as check_digit_end, dot_end as check_dot_end, trim_left_rule, trim_right_rule,
    scheduler_spans_shape, summary_header_end, no_comma, complete_spans_prefix,
    normalized_clause_text, whitespace,
    digit_end_rule, dot_end_rule, scheduler_spans_rule, normalized_clause_rule, span_bounds, scheduler_chars_rule,
};
pub use super::scheduling::parse::SummarySpans;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn scheduler_edge_offset(text: Seq<u8>, expected: Seq<u8>, edge: Edge) -> int {
    match edge {
        Edge::Start => 0,
        Edge::End => text.len() as int - expected.len() as int,
    }
}

pub open spec fn scheduler_edge_prefix(
    text: Seq<u8>, expected: Seq<u8>, offset: int, count: int,
) -> bool {
    forall |i: int| 0 <= i < count ==> text[offset + i] == #[trigger] expected[i]
}

pub open spec fn scheduler_edge_rule(text: Seq<u8>, expected: Seq<u8>, edge: Edge) -> bool {
    expected.len() <= text.len()
        && scheduler_edge_prefix(
            text, expected, scheduler_edge_offset(text, expected, edge), expected.len() as int,
        )
}

pub open spec fn scheduler_taint_reason_rule(reason: Seq<char>, result: bool) -> bool {
    let bytes = vstd::utf8::encode_utf8(reason);
    result == (reason == "node(s) had untolerated taint(s)"@
        || scheduler_edge_rule(bytes, b"node(s) had untolerated taint {"@, Edge::Start))
}

// The scheduler vocabulary identifies five diagnostic classes in priority order.
// A clause outside that vocabulary is never emitted verbatim or as a label.
pub open spec fn scheduler_reason_text_rule(reason: Seq<char>, result: Option<&'static str>) -> bool {
    let bytes = vstd::utf8::encode_utf8(reason);
    let volume =
        reason == "node(s) had volume node affinity conflict"@
        || reason == "pod has unbound immediate PersistentVolumeClaims"@
        || reason == "node(s) didn't find available persistent volumes to bind"@
        || reason == "node(s) did not have enough free storage"@
        || reason == "node(s) exceed max volume count"@
        || (scheduler_edge_rule(bytes, b"persistentvolumeclaim \""@, Edge::Start)
            && (scheduler_edge_rule(bytes, b"\" not found"@, Edge::End)
                || scheduler_edge_rule(bytes, b"\" is being deleted"@, Edge::End)));
    let placement =
        reason == "node(s) didn't match Pod's node affinity/selector"@
        || reason == "node(s) didn't match pod topology spread constraints"@
        || reason == "node(s) didn't match pod affinity rules"@
        || reason == "node(s) didn't match pod anti-affinity rules"@
        || reason == "node(s) didn't satisfy existing pods anti-affinity rules"@
        || reason == "node(s) were unschedulable"@
        || reason == "node(s) didn't have free ports for the requested pod ports"@
        || reason == "no nodes available to schedule pods"@
        || scheduler_taint_reason_rule(reason, true);
    let cpu = reason == "Insufficient cpu"@;
    let memory = reason == "Insufficient memory"@;
    let quota = scheduler_edge_rule(bytes, b"exceeded quota: "@, Edge::Start);
    let applicable_volume = !cpu && !memory && volume;
    let applicable_placement = !cpu && !memory && !volume && placement;
    let applicable_quota = !cpu && !memory && !volume && !placement && quota;
    &&& (result == Some("cpu")) == cpu
    &&& (result == Some("memory")) == (!cpu && memory)
    &&& (result == Some("volume")) == applicable_volume
    &&& (result == Some("placement")) == applicable_placement
    &&& (result == Some("quota")) == applicable_quota
    &&& (result is None) == (!cpu && !memory && !volume && !placement && !quota)
    &&& (result is None || result == Some("cpu") || result == Some("memory")
        || result == Some("volume") || result == Some("placement") || result == Some("quota"))
}

pub open spec fn scheduler_reason_rule(reason: &str, result: Option<&'static str>) -> bool {
    scheduler_reason_text_rule(reason@, result)
}

pub open spec fn label_step(before: Seq<&'static str>, reason: Seq<char>) -> Seq<&'static str> {
    let label = choose |candidate: Option<&'static str>| scheduler_reason_text_rule(reason, candidate);
    match label {
        Some(value) if !scheduler_class_seen(before, value, before.len() as int) => before.push(value),
        _ => before,
    }
}

pub open spec fn scheduler_class_seen(reported: Seq<&str>, label: &str, end: int) -> bool {
    exists |i: int| 0 <= i < end && (#[trigger] reported[i])@ == label@
}

pub open spec fn scheduler_class_step(
    before: Seq<&str>, reason: &str, after: Seq<&str>,
) -> bool {
    exists |class: Option<&'static str>| scheduler_reason_rule(reason, class) && (
        match class {
            Some(label) if !scheduler_class_seen(before, label, before.len() as int) =>
                after == before.push(label),
            _ => after == before,
        }
    )
}

pub open spec fn labels_prefix(
    chars: Seq<char>, spans: Seq<(usize, usize)>, count: nat,
) -> Seq<&'static str>
    decreases count
{
    if count == 0 {
        seq![]
    } else {
        let span = spans[count as int - 1];
        label_step(labels_prefix(chars, spans, (count - 1) as nat),
            normalized_clause_text(chars.subrange(span.0 as int, span.1 as int)))
    }
}

pub open spec fn scheduler_message_rule(chars: Seq<char>, reported: Seq<&'static str>) -> bool {
    exists |spans: Seq<(usize, usize)>, marker: Option<usize>, colon: Option<usize>|
        #[trigger] scheduler_spans_rule(chars, marker, colon, spans)
        && reported == labels_prefix(chars, spans, spans.len())
}

pub open spec fn scheduler_full_labels_rule(chars: Seq<char>, reported: Seq<&'static str>) -> bool {
    scheduler_message_rule(chars, reported)
}

pub open spec fn scheduler_fold_rule(
    chars: Seq<char>, spans: Seq<(usize, usize)>, labels: Seq<&'static str>,
) -> bool {
    labels == labels_prefix(chars, spans, spans.len())
}

}
