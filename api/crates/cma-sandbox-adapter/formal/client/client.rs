use cma_sandbox_adapter::{
    classify_scheduler_reason, complete_spans_prefix, digit_end_rule, dot_end_rule,
    first_marker_rule, labels_prefix, matches_edge, native_pool_write_parts, native_pool_write_rule,
    no_comma, normalized_clause_text, record_class, scheduler_class_step, scheduler_edge_rule,
    scheduler_reason_rule, scheduler_reason_text_rule, scheduler_spans_rule, summary_header_end,
    trim_left_rule, trim_right_rule, Edge,
};
use cma_sandbox_adapter::first_api_segment_rule;
use vstd::prelude::*;

verus! {

pub fn check_scheduler_edge(text: &[u8], expected: &[u8], edge: Edge) {
    let matched = matches_edge(text, expected, edge);
    let ghost offset = match edge {
        Edge::Start => 0,
        Edge::End => text@.len() as int - expected@.len() as int,
    };
    let ghost mismatch = exists |i: int| 0 <= i < expected@.len()
        && text@[offset + i] != #[trigger] expected@[i];
    let ghost fits = expected@.len() <= text@.len();
    assert(matched == (fits && !mismatch)); // checks scheduler_edge_rule with check_scheduler_edge in scheduler_reason_patterns_respect_exact_edges
}

proof fn scheduler_edge_literals() {
    assert(scheduler_edge_rule(seq![b'"'], seq![b'"'], Edge::End));
    assert(!scheduler_edge_rule(seq![b'"'], seq![b'"', b' '], Edge::End));
    assert(scheduler_edge_rule(seq![b'"', b' '], seq![b'"'], Edge::Start));
    assert(!scheduler_edge_rule(seq![b'"', b' '], seq![b'"'], Edge::End)) by {
        let text: Seq<u8> = seq![b'"', b' '];
        let expected: Seq<u8> = seq![b'"'];
        assert(text.len() == 2 && expected.len() == 1);
        let offset = text.len() as int - expected.len() as int;
        assert(offset == 1);
        assert(text[offset] == b' ' && expected[0] == b'"');
        if scheduler_edge_rule(text, expected, Edge::End) {
            assert(text[offset] == expected[0]);
        }
    };
}

pub fn check_scheduler_reason(reason: &str) {
    let label = classify_scheduler_reason(reason);
    proof {
        reveal_strlit("cpu");
        reveal_strlit("memory");
        reveal_strlit("volume");
        reveal_strlit("placement");
        reveal_strlit("quota");
    }
    assert((label == Some("cpu")) == (reason@ == "Insufficient cpu"@)); // checks scheduler_reason_rule with check_scheduler_reason in names_every_recognized_scheduler_reason
}

proof fn scheduler_reason_literals() {
    reveal_strlit("Insufficient cpu");
    reveal_strlit("Insufficient memory");
    assert(scheduler_reason_rule("Insufficient cpu", Some("cpu")));
    assert(scheduler_reason_rule("Insufficient memory", Some("memory")));
}

pub fn check_scheduler_class_step() {
    let mut reported = Vec::new();
    reported.push("quota");
    proof {
        reveal_strlit("quota");
        reveal_strlit("cpu");
    }

    let ghost prior = reported@;
    proof { assert(scheduler_reason_rule("Insufficient cpu", Some("cpu"))); }
    assert(!scheduler_class_step(prior, "Insufficient cpu", prior)); // checks scheduler_class_step with check_scheduler_class_step in scheduler_summary_keeps_first_seen_classes_and_ignores_preemption
    record_class(&mut reported, "Insufficient cpu");
    assert(reported@ =~= seq!["quota", "cpu"]);

    record_class(&mut reported, "Insufficient cpu");
    assert(reported@ =~= seq!["quota", "cpu"]);
}

proof fn scheduler_class_step_literals() {
    let empty = Seq::<&str>::empty();
    let seen = empty.push("cpu");
    assert(scheduler_reason_rule("Insufficient cpu", Some("cpu")));
    assert(seen.len() == 1 && seen[0]@ == "cpu"@);
    assert(scheduler_class_step(seen, "Insufficient cpu", seen));
}

pub fn check_native_pool_write(method: &str, version: Option<&str>, resource: Option<&str>) {
    let single = native_pool_write_parts(method, version, resource);
    let ghost allowed = method@ == "PATCH"@ || method@ == "DELETE"@
        || method@ == "POST"@ || method@ == "PUT"@;
    let ghost route = match (version, resource) {
        (Some(version), Some(resource)) => {
            version@ == "extensions.agents.x-k8s.io/v1beta1"@
                && (resource@ == "sandboxtemplates"@ || resource@ == "sandboxclaims"@
                    || resource@ == "sandboxwarmpools"@)
        },
        _ => false,
    };
    assert(single == (allowed && route)); // checks native_pool_write_rule with check_native_pool_write in classifies_native_pool_mutations_for_each_method_and_resource
}

proof fn native_pool_write_literals() {
    reveal_strlit("POST");
    reveal_strlit("PUT");
    reveal_strlit("PATCH");
    reveal_strlit("DELETE");
    reveal_strlit("patch");
    let version = Some("extensions.agents.x-k8s.io/v1beta1");
    assert(native_pool_write_rule("DELETE", version, Some("sandboxtemplates")));
    assert(!native_pool_write_rule("patch", version, Some("sandboxtemplates")));
    assert(!native_pool_write_rule("DELETE", version, None));
    assert(!native_pool_write_rule("DELETE", None, Some("sandboxtemplates")));
}

pub fn check_native_pool_write_uri(method: &str, path: &str) {
    use cma_sandbox_adapter::{native_pool_write_uri, native_pool_write_uri_rule};
    let single = native_pool_write_uri(method, path);
    assert(single == native_pool_write_uri_rule(method, path));

    let read = native_pool_write_uri("GET", path);
    proof {
        reveal_strlit("GET");
        reveal_strlit("POST");
        reveal_strlit("PUT");
        reveal_strlit("PATCH");
        reveal_strlit("DELETE");
    }
    assert(!read); // checks native_pool_write_uri_rule with check_native_pool_write_uri in native_pool_writes_keep_namespace_and_resource_boundaries
    let malformed = native_pool_write_uri("DELETE", "");
    proof {
        reveal_strlit("");
        assert(""@ =~= Seq::<char>::empty());
        assert(vstd::utf8::encode_utf8(Seq::<char>::empty()).len() == 0) by (compute);
    }
    assert(!malformed);
}

pub fn check_resource_segment(path: &[u8], offset: usize, resource: &[u8]) {
    use cma_sandbox_adapter::matches_resource;
    let matched = matches_resource(path, offset, resource);
    let ghost end = offset as int + resource@.len();
    let ghost exact = end <= path@.len() && (end == path@.len() || path@[end] == b'/')
        && forall |i: int| 0 <= i < resource@.len() ==> path@[offset as int + i] == #[trigger] resource@[i];
    assert(matched == exact); // checks resource_segment_rule with check_resource_segment in matches_the_resource_in_the_raw_path_segment
}

spec fn scheduler_span_client_facts(
    chars: Seq<char>, marker: Option<usize>, colon: Option<usize>, spans: Seq<(usize, usize)>,
) -> bool {
    &&& spans.len() > 0
    &&& {
        let last = spans[spans.len() - 1];
        let end = match marker { Some(index) => index as int, None => chars.len() as int };
        &&& last.1 == end
        &&& spans[0].0 == summary_header_end(chars.take(end), colon)
        &&& first_marker_rule(chars, ". preemption:"@, marker)
        &&& first_marker_rule(chars.take(end), ": "@, colon)
        &&& last.0 <= last.1
        &&& no_comma(chars, last.0 as int, end)
        &&& complete_spans_prefix(chars, spans[0].0 as int, last.0 as int, spans.drop_last())
    }
}

proof fn scheduler_span_endpoints(
    chars: Seq<char>, marker: Option<usize>, colon: Option<usize>, spans: Seq<(usize, usize)>,
)
    requires scheduler_spans_rule(chars, marker, colon, spans), spans.len() > 0,
    ensures scheduler_span_client_facts(chars, marker, colon, spans),
{
    assert(spans.drop_last() =~= spans.take(spans.len() as int - 1));
}

/// An empty Kubernetes diagnostic cannot contribute a recognized label.
proof fn empty_scheduler_message(
    spans: Seq<(usize, usize)>, marker: Option<usize>, colon: Option<usize>, labels: Seq<&'static str>,
)
    requires scheduler_spans_rule(Seq::<char>::empty(), marker, colon, spans),
        labels == labels_prefix(Seq::<char>::empty(), spans, spans.len()),
    ensures labels.len() == 0,
{
    let chars = Seq::<char>::empty();
    reveal_strlit("");
    assert(""@ =~= chars);
    scheduler_span_endpoints(chars, marker, colon, spans);
    let last = spans[spans.len() - 1];
    let end = match marker { Some(index) => index as int, None => 0int };
    reveal_strlit(". preemption:");
    assert(end == 0);
    assert(last.0 == 0 && last.1 == 0);
    if spans.len() > 1 {
        let prefix = spans.drop_last();
        assert(prefix[0].1 < last.0);
    }
    assert(spans =~= seq![(0usize, 0usize)]);
    assert(labels == labels_prefix(chars, spans, 1));
    reveal_with_fuel(labels_prefix, 2);
    assert(chars.subrange(0, 0) =~= chars);
    assert(trim_left_rule(chars, 0, 0, 0));
    assert(trim_right_rule(chars, 0, 0, 0));
    assert(digit_end_rule(chars, 0, 0, 0));
    assert(dot_end_rule(chars, 0, 0, 0));
    assert(normalized_clause_text(chars) =~= chars);
    reveal_strlit("Insufficient cpu");
    reveal_strlit("Insufficient memory");
    reveal_strlit("node(s) had volume node affinity conflict");
    reveal_strlit("pod has unbound immediate PersistentVolumeClaims");
    reveal_strlit("node(s) didn't find available persistent volumes to bind");
    reveal_strlit("node(s) did not have enough free storage");
    reveal_strlit("node(s) exceed max volume count");
    reveal_strlit("node(s) didn't match Pod's node affinity/selector");
    reveal_strlit("node(s) didn't match pod topology spread constraints");
    reveal_strlit("node(s) didn't match pod affinity rules");
    reveal_strlit("node(s) didn't match pod anti-affinity rules");
    reveal_strlit("node(s) didn't satisfy existing pods anti-affinity rules");
    reveal_strlit("node(s) were unschedulable");
    reveal_strlit("node(s) didn't have free ports for the requested pod ports");
    reveal_strlit("no nodes available to schedule pods");
    assert(vstd::utf8::encode_utf8(""@).len() == 0) by (compute);
    assert(vstd::utf8::encode_utf8(chars).len() == 0);
    assert(scheduler_reason_text_rule(chars, None));
    let result = choose |candidate: Option<&'static str>| scheduler_reason_text_rule(chars, candidate);
    assert(result.is_none());
}

proof fn empty_label_consequence(chars: Seq<char>, labels: Seq<&'static str>)
    requires chars == Seq::<char>::empty(),
    ensures
        (exists |spans: Seq<(usize, usize)>, marker: Option<usize>, colon: Option<usize>|
            #[trigger] scheduler_spans_rule(chars, marker, colon, spans)
            && labels == labels_prefix(chars, spans, spans.len())) ==> labels.len() == 0,
{
    if exists |spans: Seq<(usize, usize)>, marker: Option<usize>, colon: Option<usize>|
        #[trigger] scheduler_spans_rule(chars, marker, colon, spans)
        && labels == labels_prefix(chars, spans, spans.len())
    {
        let (spans, marker, colon) = choose |spans: Seq<(usize, usize)>, marker: Option<usize>, colon: Option<usize>|
            #[trigger] scheduler_spans_rule(chars, marker, colon, spans)
            && labels == labels_prefix(chars, spans, spans.len());
        empty_scheduler_message(spans, marker, colon, labels);
    }
}

pub fn check_scheduler_message() {
    use cma_sandbox_adapter::check_scheduler_classes;
    let labels = check_scheduler_classes("");
    proof {
        reveal_strlit("");
        assert(""@ =~= Seq::<char>::empty());
        empty_label_consequence(""@, labels@);
    }
    assert(labels@.len() == 0); // checks scheduler_message_rule with check_scheduler_message in scheduler_summary_keeps_first_seen_classes_and_ignores_preemption
}

pub fn check_scheduler_spans(chars: &[char]) {
    use cma_sandbox_adapter::check_scheduler_summary_spans;
    let summary = check_scheduler_summary_spans(chars);
    let ghost spans = summary.clauses@;
    assert(spans.len() > 0); // checks scheduler_spans_rule with check_scheduler_spans in scheduler_summary_keeps_first_seen_classes_and_ignores_preemption
    proof { scheduler_span_endpoints(chars@, summary._preemption, summary._colon, spans); }
    assert(scheduler_span_client_facts(chars@, summary._preemption, summary._colon, spans));
}

pub fn check_scheduler_labels() {
    use cma_sandbox_adapter::{check_scheduler_summary_spans, labels_from_spans};
    let chars: &[char] = &[];
    let summary = check_scheduler_summary_spans(chars);
    let labels = labels_from_spans(chars, &summary);
    proof {
        assert(chars@ =~= Seq::<char>::empty());
        empty_label_consequence(chars@, labels@);
    }
    assert(labels@.len() == 0); // checks scheduler_full_labels_rule with check_scheduler_labels in scheduler_summary_keeps_first_seen_classes_and_ignores_preemption
}

pub fn check_scheduler_label_fold(chars: &[char]) {
    use cma_sandbox_adapter::{check_scheduler_summary_spans, collect_labels, labels_prefix};
    let empty = collect_labels(chars, &[]);
    assert(empty@.len() == 0); // checks scheduler_fold_rule with check_scheduler_label_fold in scheduler_summary_keeps_first_seen_classes_and_ignores_preemption
    let summary = check_scheduler_summary_spans(chars);
    let labels = collect_labels(chars, summary.clauses.as_slice());
    assert(labels@ == labels_prefix(chars@, summary.clauses@, summary.clauses@.len()));
}

pub fn check_scheduler_chars_projection(text: &str) {
    use cma_sandbox_adapter::check_scheduler_chars;
    let chars = check_scheduler_chars(text);
    assert(chars@ == text@); // checks scheduler_chars_rule with check_scheduler_chars_projection in scheduler_summary_keeps_first_seen_classes_and_ignores_preemption
    let literal = check_scheduler_chars("é🙂");
    proof { reveal_strlit("é🙂"); }
    assert(literal@ =~= seq!['é', '🙂']);
    let empty = check_scheduler_chars("");
    proof { reveal_strlit(""); }
    assert(empty@.len() == 0);
}

pub fn check_scheduler_marker_match(chars: &[char], marker: &[char], offset: usize) {
    use cma_sandbox_adapter::matches_chars;
    let found = matches_chars(chars, offset, marker);
    let ghost expected = offset as int + marker@.len() <= chars@.len()
        && forall |i: int| 0 <= i < marker@.len() ==> chars@[offset as int + i] == #[trigger] marker@[i];
    assert(found == expected); // checks chars_match_at with check_scheduler_marker_match in scheduler_summary_keeps_first_seen_classes_and_ignores_preemption
    let exact = matches_chars(&['x'], 0, &['x']);
    let beyond = matches_chars(&['x'], 1, &['x']);
    assert(exact);
    assert(!beyond);
}

pub fn check_scheduler_first_marker(chars: &[char], marker: &[char]) {
    use cma_sandbox_adapter::{chars_match_at, first_marker};
    let found = first_marker(chars, marker);
    let ghost expected = match found {
        Some(index) => chars_match_at(chars@, index as int, marker@)
            && forall |pos: int| 0 <= pos < index ==> !#[trigger] chars_match_at(chars@, pos, marker@),
        None => forall |pos: int| 0 <= pos <= chars@.len() ==> !#[trigger] chars_match_at(chars@, pos, marker@),
    };
    assert(expected); // checks first_marker_rule with check_scheduler_first_marker in scheduler_summary_keeps_first_seen_classes_and_ignores_preemption
    let repeated = ['x', 'x'];
    let needle = ['x'];
    let first = first_marker(&repeated, &needle);
    proof {
        assert(repeated@ =~= seq!['x', 'x']);
        assert(needle@ =~= seq!['x']);
        assert(chars_match_at(repeated@, 0, needle@));
    }
    proof {
        if let Some(index) = first {
            if index > 0 {
                assert(!chars_match_at(repeated@, 0, needle@));
            }
        } else {
            assert(!chars_match_at(repeated@, 0, needle@));
        }
    }
    assert(first == Some(0usize));
    let absent = first_marker(&[], &['x']);
    assert(absent.is_none());
}

pub fn check_scheduler_normalization(chars: &[char]) {
    use cma_sandbox_adapter::{check_normalized_clause, normalized_clause_text};
    let reason = check_normalized_clause(chars);
    assert(reason@ =~= normalized_clause_text(chars@)); // checks normalized_clause_rule with check_scheduler_normalization in scheduler_summary_keeps_first_seen_classes_and_ignores_preemption
}

pub fn check_scheduler_trim_left(chars: &[char]) {
    use cma_sandbox_adapter::{check_trim_left, whitespace};
    let end = chars.len();
    let index = check_trim_left(chars, 0, end);
    let ghost exact = index <= end
        && (forall |j: int| 0 <= j < index ==> whitespace(#[trigger] chars@[j]))
        && (index == end || !whitespace(chars@[index as int]));
    assert(exact); // checks trim_left_rule with check_scheduler_trim_left in scheduler_summary_keeps_first_seen_classes_and_ignores_preemption
    let literal = [' ', '\t', 'x'];
    let edge = check_trim_left(&literal, 0, literal.len());
    assert(edge == 2);
    let empty = check_trim_left(&[], 0, 0);
    assert(empty == 0);
}

pub fn check_scheduler_trim_right(chars: &[char]) {
    use cma_sandbox_adapter::{check_trim_right, whitespace};
    let end = chars.len();
    let index = check_trim_right(chars, 0, end);
    let ghost exact = index <= end
        && (forall |j: int| index <= j < end ==> whitespace(#[trigger] chars@[j]))
        && (index == 0 || !whitespace(chars@[index as int - 1]));
    assert(exact); // checks trim_right_rule with check_scheduler_trim_right in scheduler_summary_keeps_first_seen_classes_and_ignores_preemption
    let literal = ['x', '\t', ' '];
    let edge = check_trim_right(&literal, 0, literal.len());
    assert(edge == 1);
    let empty = check_trim_right(&[], 0, 0);
    assert(empty == 0);
}

pub fn check_scheduler_digit_end(chars: &[char]) {
    use cma_sandbox_adapter::check_digit_end;
    let end = chars.len();
    let index = check_digit_end(chars, 0, end);
    let ghost exact = index <= end
        && (forall |j: int| 0 <= j < index ==> '0' <= #[trigger] chars@[j] <= '9')
        && (index == end || !('0' <= chars@[index as int] <= '9'));
    assert(exact); // checks digit_end_rule with check_scheduler_digit_end in scheduler_summary_keeps_first_seen_classes_and_ignores_preemption
    let literal = ['1', '2', 'x'];
    let edge = check_digit_end(&literal, 0, literal.len());
    assert(edge == 2);
    let empty = check_digit_end(&[], 0, 0);
    assert(empty == 0);
}

pub fn check_scheduler_dot_end(chars: &[char]) {
    use cma_sandbox_adapter::check_dot_end;
    let end = chars.len();
    let index = check_dot_end(chars, 0, end);
    let ghost exact = index <= end
        && (forall |j: int| index <= j < end ==> #[trigger] chars@[j] == '.')
        && (index == 0 || chars@[index as int - 1] != '.');
    assert(exact); // checks dot_end_rule with check_scheduler_dot_end in scheduler_summary_keeps_first_seen_classes_and_ignores_preemption
    let literal = ['x', '.', '.'];
    let edge = check_dot_end(&literal, 0, literal.len());
    assert(edge == 1);
    let empty = check_dot_end(&[], 0, 0);
    assert(empty == 0);
}

pub fn check_delete_fence(uid: Option<String>, version: Option<String>) {
    use cma_sandbox_adapter::{delete_fence, DeleteFenceRefusal};
    let ghost observed = (uid, version);
    let selected = delete_fence(uid, version);
    let ghost expected = match observed {
        (None, _) => selected == Err(DeleteFenceRefusal::MissingUid),
        (Some(id), _) if id@.len() == 0 => selected == Err(DeleteFenceRefusal::MissingUid),
        (Some(_), None) => selected == Err(DeleteFenceRefusal::MissingResourceVersion),
        (Some(_), Some(rv)) if rv@.len() == 0 => selected == Err(DeleteFenceRefusal::MissingResourceVersion),
        (Some(id), Some(rv)) => selected.is_ok()
            && selected->Ok_0.0@ == id@ && selected->Ok_0.1@ == rv@,
    };
    assert(expected); // checks delete_fence_rule with check_delete_fence in fenced_delete_preserves_exact_preconditions_and_refusal_order
}

pub fn check_retiring_pod(
    namespace: Option<&str>,
    pod_name: &str,
    owner: Option<cma_sandbox_adapter::RetiringPodOwner<'_>>,
    member_namespace: &str,
    member_name: &str,
    member_uid: &str,
) {
    use cma_sandbox_adapter::retiring_pod_matches;
    let ghost identity = owner.is_some()
        && owner->Some_0.api_version@ == "agents.x-k8s.io/v1beta1"@
        && owner->Some_0.kind@ == "Sandbox"@ && owner->Some_0.controller == Some(true)
        && owner->Some_0.name@ == member_name@ && owner->Some_0.uid@ == member_uid@;
    let accepted = retiring_pod_matches(namespace, pod_name, owner, member_namespace, member_name, member_uid);
    let ghost expected = identity && namespace.is_some() && namespace->Some_0@ == member_namespace@ && pod_name@ == member_name@;
    assert(accepted == expected); // checks retiring_pod_matches_rule with check_retiring_pod in retiring_pod_requires_the_exact_recorded_member
}

pub fn check_retiring_deadline(deadline: i64, observed_at: i64, grace: Option<i64>) {
    use cma_sandbox_adapter::retiring_stop_advances;
    let advances = retiring_stop_advances(deadline, observed_at, grace);
    let ghost expected = deadline as int - observed_at as int >= 16 && grace.is_some() && grace->Some_0 >= 16;
    assert(advances == expected); // checks retiring_stop_advances_rule with check_retiring_deadline in retiring_stop_only_advances_a_longer_deadline
}

pub fn check_first_api_segment(segments: &[&str]) {
    use cma_sandbox_adapter::first_api_segment;
    let found = first_api_segment(segments);
    let ghost expected = match found {
        Some(index) => index < segments@.len()
            && (segments@[index as int]@ == "api"@ || segments@[index as int]@ == "apis"@)
            && forall |i: int| 0 <= i < index ==> (#[trigger] segments@[i]@ != "api"@ && segments@[i]@ != "apis"@),
        None => forall |i: int| 0 <= i < segments@.len() ==> (#[trigger] segments@[i]@ != "api"@ && segments@[i]@ != "apis"@),
    };
    assert(expected); // checks first_api_segment_rule with check_first_api_segment in kube_census_keeps_raw_resource_and_verb_rules
}

proof fn unique_api_segment(segments: Seq<&str>, left: Option<usize>, right: Option<usize>)
    requires first_api_segment_rule(segments, left), first_api_segment_rule(segments, right),
    ensures left == right,
{
    use cma_sandbox_adapter::api_path_segment;
    match (left, right) {
        (Some(left), Some(right)) => {
            if left < right {
                assert(!api_path_segment(segments[left as int]));
            } else if right < left {
                assert(!api_path_segment(segments[right as int]));
            }
        },
        (Some(found), None) | (None, Some(found)) => {
            assert(!api_path_segment(segments[found as int]));
        },
        (None, None) => {},
    }
}

pub fn check_kube_resource_fields() {
    use cma_sandbox_adapter::{
        fields_at_marker, first_api_segment_rule, kube_resource_fields,
    };
    let segments = ["api", "v1", "namespaces", "fixture", "pods", "name", "log"];
    let fields = kube_resource_fields(&segments);
    proof {
        reveal_strlit("api"); reveal_strlit("v1"); reveal_strlit("namespaces");
        reveal_strlit("fixture"); reveal_strlit("pods"); reveal_strlit("name"); reveal_strlit("log");
        assert(first_api_segment_rule(segments@, Some(0usize)));
        if fields.is_some() {
            let marker = choose |marker: Option<usize>| #[trigger] first_api_segment_rule(segments@, marker)
                && fields == fields_at_marker(segments@, marker);
            unique_api_segment(segments@, marker, Some(0usize));
        }
    }
    let ghost expected = fields.is_some()
        && fields->Some_0.0@ == "namespace"@
        && fields->Some_0.1@ == "pods"@
        && fields->Some_0.2.is_some()
        && fields->Some_0.2->Some_0@ == "log"@
        && fields->Some_0.3;
    assert(expected); // checks kube_resource_fields_rule with check_kube_resource_fields in kube_census_keeps_raw_resource_and_verb_rules
}

pub fn check_kube_label(bytes: &[u8]) {
    use cma_sandbox_adapter::kube_resource_label_valid;
    let accepted = kube_resource_label_valid(bytes);
    let ghost invalid = exists |i: int| 0 <= i < bytes@.len() && !(97 <= #[trigger] bytes@[i] <= 122 || 48 <= bytes@[i] <= 57 || bytes@[i] == 45 || bytes@[i] == 46 || bytes@[i] == 47);
    assert(accepted == !invalid); // checks kube_resource_label_valid_rule with check_kube_label in kube_census_keeps_raw_resource_and_verb_rules
}

pub fn check_kube_verb() {
    use cma_sandbox_adapter::kube_request_verb;
    let selected = kube_request_verb("DELETE", false, true);
    proof {
        reveal_strlit("DELETE"); reveal_strlit("GET"); reveal_strlit("HEAD");
        reveal_strlit("POST"); reveal_strlit("PUT"); reveal_strlit("PATCH");
    }
    assert(selected@ == "deletecollection"@); // checks kube_request_verb_rule with check_kube_verb in kube_census_keeps_raw_resource_and_verb_rules
}

pub fn check_kube_watch_pair() {
    use cma_sandbox_adapter::kube_watch_pair;
    let long = kube_watch_pair("watch=true");
    let short = kube_watch_pair("watch=1");
    let excluded = kube_watch_pair("watch=False");
    proof {
        reveal_strlit("watch=true"); reveal_strlit("watch=1"); reveal_strlit("watch=False");
    }
    assert(long && short && !excluded); // checks kube_watch_pair_rule with check_kube_watch_pair in kube_census_keeps_raw_resource_and_verb_rules
}

pub fn check_retirement_definition() {
    use cma_sandbox_adapter::{verify_retirement_definition, ObservedRetirementDefinition, RetirementDefinition, RetirementDefinitionRefusal};
    let result = verify_retirement_definition(
        ObservedRetirementDefinition { namespace: Some("foreign"), deployment: Some("owner"), uid: Some("wrong"), kind: None, config_digest: None },
        RetirementDefinition { namespace: "test", deployment: "owner", uid: Some("uid"), kind: "SandboxWarmPool", config_digest: "digest" },
    );
    proof { reveal_strlit("foreign"); reveal_strlit("test"); }
    assert(result == Err(RetirementDefinitionRefusal::ForeignDeployment)); // checks retirement_definition_rule with check_retirement_definition in native_retirement_rejects_foreign_and_changed_definitions_in_order
}

pub fn check_aborted_claim(namespace: Option<&str>, deployment: Option<&str>, key: Option<&str>, expected_namespace: &str, expected_deployment: &str, expected_key: &str) {
    use cma_sandbox_adapter::aborted_claim_matches;
    let matched = aborted_claim_matches(namespace, deployment, key, expected_namespace, expected_deployment, expected_key);
    let ghost exact = match (namespace, deployment, key) {
        (Some(namespace), Some(deployment), Some(key)) =>
            namespace@ == expected_namespace@ && deployment@ == expected_deployment@ && key@ == expected_key@,
        _ => false,
    };
    assert(matched == exact); // checks aborted_claim_matches_rule with check_aborted_claim in native_claim_checks_distinguish_each_authority_field
}

pub fn check_different_claim_controller() {
    use cma_sandbox_adapter::different_claim_controller;
    let conflicting = different_claim_controller("extensions.agents.x-k8s.io/v1beta1", "SandboxClaim", Some(true), "new", "old");
    proof {
        reveal_strlit("extensions.agents.x-k8s.io/v1beta1"); reveal_strlit("SandboxClaim");
        reveal_strlit("new"); reveal_strlit("old");
    }
    assert(conflicting); // checks different_claim_controller_rule with check_different_claim_controller in native_claim_checks_distinguish_each_authority_field
}

pub fn check_retiring_grace() {
    use cma_sandbox_adapter::{retiring_grace_allowed, RetiringPodShape};
    let allowed = retiring_grace_allowed(RetiringPodShape {
        runtime_name: Some("runtime"),
        entrypoint: Some("/supervisor"),
        runtime_lifecycle_hook: false,
        share_process_namespace: false,
        host_pid: true,
        persistent_init_or_hook: false,
        grace_seconds: Some(31),
    }, "/supervisor");
    assert(!allowed); // checks retiring_grace_allowed_rule with check_retiring_grace in retiring_pod_stop_refuses_altered_runtime_shape
}

pub fn check_pool_write_label() {
    use cma_sandbox_adapter::ProviderWrite;
    let result = ProviderWrite::PoolPatch.as_str();
    assert(result@ == "pool_patch"@); // checks write_label_rule with check_pool_write_label in pool_trace_retains_attempt_order_and_unanswered_tail
}

pub fn check_pool_write_refusal(uid: String) {
    use cma_sandbox_adapter::PoolWriteDecision;
    let ghost original = uid;
    let result = PoolWriteDecision::refusal(Some(uid), true, 7, Some(11));
    let ghost exact = result == Some(PoolWriteDecision::RefusedDeleting { pool_uid: Some(original) });
    assert(exact); // checks pool_write_refusal_rule with check_pool_write_refusal in pool_trace_preserves_refusal_evidence_and_priority
}

pub fn check_pool_decision_label() {
    use cma_sandbox_adapter::PoolWriteDecision;
    let decision = PoolWriteDecision::Written { pool_uid: None };
    let label = decision.as_str();
    assert(label@ == "written"@); // checks pool_decision_label_rule with check_pool_decision_label in pool_trace_preserves_refusal_evidence_and_priority
}

pub fn check_pool_decision_uid(uid: String) {
    use cma_sandbox_adapter::PoolWriteDecision;
    let ghost bytes = uid@;
    let decision = PoolWriteDecision::Written { pool_uid: Some(uid) };
    let observed = decision.pool_uid();
    assert(observed.is_some() && observed->Some_0@ == bytes); // checks pool_decision_uid_rule with check_pool_decision_uid in pool_trace_preserves_refusal_evidence_and_priority
}

pub fn check_pool_observed_fence() {
    use cma_sandbox_adapter::PoolWriteDecision;
    let decision = PoolWriteDecision::RefusedStaleFence { pool_uid: None, held_fence: 7, observed_fence: 11 };
    let observed = decision.observed_fence();
    assert(observed == Some(11u64)); // checks pool_observed_fence_rule with check_pool_observed_fence in pool_trace_preserves_refusal_evidence_and_priority
}

pub fn check_pool_create_sent() {
    use cma_sandbox_adapter::{PoolReconcileTrace, ProviderWrite};
    let mut trace = PoolReconcileTrace { writes_attempted: Vec::new(), pool: None, creates_unanswered: Vec::new() };
    trace.create_sent(ProviderWrite::PoolCreate);
    let ghost exact = trace.writes_attempted@ =~= seq![ProviderWrite::PoolCreate]
        && trace.creates_unanswered@ =~= seq![ProviderWrite::PoolCreate] && trace.pool.is_none();
    assert(exact); // checks pool_create_sent_rule with check_pool_create_sent in pool_trace_retains_attempt_order_and_unanswered_tail
}

pub fn check_pool_timed_out_reply() {
    use cma_sandbox_adapter::{PoolCreateReply, PoolReconcileTrace, ProviderWrite};
    let mut trace = PoolReconcileTrace { writes_attempted: Vec::new(), pool: None, creates_unanswered: Vec::new() };
    trace.create_sent(ProviderWrite::PoolCreate);
    trace.record_create_reply(ProviderWrite::PoolCreate, PoolCreateReply::Status(408));
    let ghost retained = trace.creates_unanswered@ =~= seq![ProviderWrite::PoolCreate];
    assert(retained); // checks pool_create_reply_rule with check_pool_timed_out_reply in pool_trace_retains_attempt_order_and_unanswered_tail
}

pub fn check_claim_member_authority(claim_uid: &str) {
    use cma_sandbox_adapter::{
        claim_member_matches, ClaimMemberIdentity, NativeOwnerReference, ObservedClaimMember,
        NATIVE_POOL_API_VERSION,
    };
    let result = claim_member_matches(
        ObservedClaimMember {
            namespace: Some("test"),
            name: "member",
            uid: Some("member-uid"),
            resource_version: Some("16"),
            terminating: false,
            sole_owner: Some(NativeOwnerReference {
                api_version: NATIVE_POOL_API_VERSION,
                kind: "SandboxClaim",
                controller: Some(true),
                name: "claim",
                uid: "foreign",
            }),
        },
        ClaimMemberIdentity {
            namespace: "test",
            member_name: Some("member"),
            claim_name: "claim",
            claim_uid,
        },
    );
    proof { reveal_strlit("member-uid"); reveal_strlit("16"); }
    assert(result == (claim_uid@ == "foreign"@)); // checks claim_member_matches_rule with check_claim_member_authority in claim_member_authority_requires_live_identity_and_one_exact_controller
}

pub fn check_aborted_member_ownership(
    observed: &str, owner: Option<&str>, member: &str, claim: &str,
) {
    use cma_sandbox_adapter::aborted_member_owned;
    let pinned = aborted_member_owned(observed, owner, Some(member), Some(claim));
    assert(pinned == (observed@ == member@)); // checks aborted_member_owned_rule with check_aborted_member_ownership in aborted_cleanup_deletes_only_the_retained_descendants
    let original = aborted_member_owned("member-1", None, Some("member-1"), Some("claim-1"));
    let replacement = aborted_member_owned(
        "member-2", Some("claim-1"), Some("member-1"), Some("claim-1"),
    );
    proof { reveal_strlit("member-1"); reveal_strlit("member-2"); }
    assert(original);
    assert(!replacement);
}

pub fn check_aborted_pod_ownership(owner: &str, member: &str, deployment: &str) {
    use cma_sandbox_adapter::aborted_pod_owned;
    let pinned = aborted_pod_owned(Some(owner), Some(member), Some(deployment), deployment);
    assert(pinned == (owner@ == member@)); // checks aborted_pod_owned_rule with check_aborted_pod_ownership in aborted_cleanup_deletes_only_the_retained_descendants
    let original = aborted_pod_owned(Some("member-1"), Some("member-1"), None, "pool");
    let replacement = aborted_pod_owned(
        Some("member-2"), Some("member-1"), Some("pool"), "pool",
    );
    let no_owner = aborted_pod_owned(None, None, Some("pool"), "pool");
    proof { reveal_strlit("member-1"); reveal_strlit("member-2"); }
    assert(original);
    assert(!replacement);
    assert(!no_owner);
}

pub fn check_aborted_storage_ownership(observed: &str, owner: Option<&str>, volume: &str) {
    use cma_sandbox_adapter::aborted_storage_owned;
    let pinned = aborted_storage_owned(observed, owner, Some(volume), None, true);
    assert(pinned == (observed@ == volume@)); // checks aborted_storage_owned_rule with check_aborted_storage_ownership in aborted_cleanup_deletes_only_the_retained_descendants
    let detached = aborted_storage_owned("pvc-1", None, Some("pvc-1"), Some("member-1"), true);
    let replacement = aborted_storage_owned(
        "pvc-2", Some("member-1"), Some("pvc-1"), Some("member-1"), true,
    );
    let no_claim = aborted_storage_owned("pvc-1", Some("member-1"), None, None, false);
    proof { reveal_strlit("pvc-1"); reveal_strlit("pvc-2"); }
    assert(detached);
    assert(!replacement);
    assert(!no_claim);
}

pub fn check_retained_claim_uid(observed: Option<&str>, retained: &str) {
    use cma_sandbox_adapter::claim_receipt_uid_matches;
    let matches = claim_receipt_uid_matches(observed, retained);
    assert(matches == (observed.is_some() && observed->Some_0@ == retained@)); // checks claim_receipt_uid_rule with check_retained_claim_uid in cleanup_watch::claim_observation_and_deletion_preserve_retained_authority
    let present = claim_receipt_uid_matches(Some("claim-1"), "claim-1");
    let missing = claim_receipt_uid_matches(None, "claim-1");
    let replacement = claim_receipt_uid_matches(Some("claim-2"), "claim-1");
    proof { reveal_strlit("claim-1"); reveal_strlit("claim-2"); }
    assert(present && !missing && !replacement);
}

pub fn check_retained_claim_assignment(observed: Option<&str>, retained: Option<&str>) {
    use cma_sandbox_adapter::claim_receipt_assignment_matches;
    let matches = claim_receipt_assignment_matches(observed, retained);
    let ghost conflicts = retained.is_some() && (observed.is_none() || observed->Some_0@ != retained->Some_0@);
    assert(matches == !conflicts); // checks claim_receipt_assignment_rule with check_retained_claim_assignment in cleanup_watch::claim_observation_and_deletion_preserve_retained_authority
    let first = claim_receipt_assignment_matches(Some("member-1"), None);
    let same = claim_receipt_assignment_matches(Some("member-1"), Some("member-1"));
    let changed = claim_receipt_assignment_matches(Some("member-2"), Some("member-1"));
    let lost = claim_receipt_assignment_matches(None, Some("member-1"));
    proof { reveal_strlit("member-1"); reveal_strlit("member-2"); }
    assert(first && same && !changed && !lost);
}

pub fn check_cleanup_pod_metadata(
    namespace: Option<&str>, watched: &str, uid: Option<&str>, name: &str,
) {
    use cma_sandbox_adapter::cleanup_pod_metadata_complete;
    let complete = cleanup_pod_metadata_complete(namespace, watched, uid, name);
    let ghost acceptable = namespace.is_some() && namespace->Some_0@ == watched@
        && uid.is_some() && uid->Some_0@.len() > 0 && name@.len() > 0;
    assert(complete == acceptable); // checks cleanup_pod_metadata_rule with check_cleanup_pod_metadata in cleanup_watch::cleanup_watch_requires_affirmative_pod_absence
    let present = cleanup_pod_metadata_complete(Some("test"), "test", Some("pod-uid"), "pod");
    let incomplete = cleanup_pod_metadata_complete(Some("test"), "test", Some(""), "pod");
    proof { reveal_strlit("pod-uid"); reveal_strlit("pod"); reveal_strlit(""); }
    assert(present && !incomplete);
}

pub fn check_cleanup_watch_end(marker: Option<&str>, version: &str) {
    use cma_sandbox_adapter::cleanup_watch_initial_end;
    let complete = cleanup_watch_initial_end(marker, version);
    let ghost initial_end = marker.is_some() && marker->Some_0@ == "true"@
        && version@.len() > 0 && version@ != "0"@;
    assert(complete == initial_end); // checks cleanup_watch_end_rule with check_cleanup_watch_end in cleanup_watch::cleanup_watch_requires_affirmative_pod_absence
    let affirmative = cleanup_watch_initial_end(Some("true"), "41");
    let unset = cleanup_watch_initial_end(Some("true"), "0");
    let ordinary = cleanup_watch_initial_end(None, "41");
    proof { reveal_strlit("41"); reveal_strlit("0"); }
    assert(affirmative && !unset && !ordinary);
}

pub fn check_cleanup_pod_owner(
    kind: &str, name: &str, uid: &str, claim_name: &str, claim_uid: &str, retained: bool,
) {
    use cma_sandbox_adapter::cleanup_pod_owner_matches;
    let owned = cleanup_pod_owner_matches(kind, name, uid, claim_name, claim_uid, retained);
    let ghost claim_reference = kind@ == "SandboxClaim"@ && name@ == claim_name@;
    assert(owned == (uid@ == claim_uid@ || retained || claim_reference)); // checks cleanup_pod_owner_rule with check_cleanup_pod_owner in cleanup_watch::cleanup_watch_requires_affirmative_pod_absence
    let owned_name = cleanup_pod_owner_matches(
        "SandboxClaim", "claim", "foreign", "claim", "claim-uid", false,
    );
    let other_kind = cleanup_pod_owner_matches(
        "Sandbox", "claim", "foreign", "claim", "claim-uid", false,
    );
    proof {
        reveal_strlit("SandboxClaim"); reveal_strlit("Sandbox");
        reveal_strlit("foreign"); reveal_strlit("claim-uid");
    }
    assert(owned_name && !other_kind);
}

pub fn check_cleanup_pod_orphan(
    owners: usize, controller: Option<bool>, pod: &str, parent: &str, cold: bool, warm: bool,
) {
    use cma_sandbox_adapter::cleanup_pod_orphan_is_foreign;
    let foreign = cleanup_pod_orphan_is_foreign(owners, controller, pod, parent, cold, warm);
    let ghost identified_owner = owners == 1 && controller == Some(true) && pod@ == parent@;
    assert(foreign == (identified_owner && (cold || warm))); // checks cleanup_pod_orphan_rule with check_cleanup_pod_orphan in cleanup_watch::cleanup_watch_requires_affirmative_pod_absence
    let single = cleanup_pod_orphan_is_foreign(1, Some(true), "pod", "pod", true, false);
    let ambiguous = cleanup_pod_orphan_is_foreign(2, Some(true), "pod", "pod", true, false);
    assert(single && !ambiguous);
}

pub fn check_cleanup_provenance_hex(value: &str, size: usize) {
    use cma_sandbox_adapter::cleanup_provenance_hex;
    use vstd::string::StringSliceAdditionalSpecFns;
    let accepted = cleanup_provenance_hex(value, size);
    let ghost bytes = value.spec_bytes();
    let ghost outside_alphabet = exists |i: int| 0 <= i < bytes.len()
        && !(48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102);
    assert(accepted == (bytes.len() == size && !outside_alphabet)); // checks cleanup_provenance_hex_rule with check_cleanup_provenance_hex in cleanup_watch::cleanup_watch_requires_affirmative_pod_absence
    let empty = cleanup_provenance_hex("", 0);
    let unexpected = cleanup_provenance_hex("", 1);
    proof { reveal_strlit(""); }
    assert(empty && !unexpected);
}

pub fn check_cleanup_parent_anchor(
    namespace: Option<&str>, name: &str, uid: Option<&str>,
    expected_namespace: &str, expected_name: &str, expected_uid: &str,
) {
    use cma_sandbox_adapter::cleanup_parent_anchor_matches;
    let matched = cleanup_parent_anchor_matches(
        namespace, name, uid, expected_namespace, expected_name, expected_uid,
    );
    let ghost same_place = namespace.is_some()
        && namespace->Some_0@ == expected_namespace@ && name@ == expected_name@;
    let ghost exact_uid = uid.is_some() && uid->Some_0@ == expected_uid@;
    assert(matched == (same_place && exact_uid)); // checks cleanup_parent_anchor_rule with check_cleanup_parent_anchor in cleanup_watch::cleanup_watch_requires_affirmative_pod_absence
    let original = cleanup_parent_anchor_matches(Some("test"), "member", Some("uid"), "test", "member", "uid");
    let replaced = cleanup_parent_anchor_matches(Some("test"), "member", Some("other"), "test", "member", "uid");
    proof { reveal_strlit("uid"); reveal_strlit("other"); }
    assert(original && !replaced);
}

pub fn check_cleanup_parent_controller(
    controller: Option<cma_sandbox_adapter::NativeOwnerReference<'_>>, valid_ids: bool,
    claim_name: &str, claim_uid: &str,
) {
    use cma_sandbox_adapter::{cleanup_parent_controller_is_foreign, NativeOwnerReference};
    let ghost existing = controller;
    let foreign = cleanup_parent_controller_is_foreign(controller, valid_ids, claim_name, claim_uid);
    let ghost owner = existing->Some_0;
    let ghost type_valid = owner.kind@ == "SandboxClaim"@ || owner.kind@ == "SandboxWarmPool"@;
    let ghost foreign_identity = owner.name@ != claim_name@ && owner.uid@ != claim_uid@;
    let ghost exact_native_controller = owner.controller == Some(true)
        && owner.api_version@ == "extensions.agents.x-k8s.io/v1beta1"@;
    assert(foreign == (existing.is_some() && valid_ids && type_valid && foreign_identity && exact_native_controller)); // checks cleanup_parent_controller_rule with check_cleanup_parent_controller in cleanup_watch::cleanup_watch_requires_affirmative_pod_absence
    let warm_pool = NativeOwnerReference {
        api_version: "extensions.agents.x-k8s.io/v1beta1", kind: "SandboxWarmPool",
        controller: Some(true), name: "other-pool", uid: "other-pool-uid",
    };
    let verified = cleanup_parent_controller_is_foreign(Some(warm_pool), true, "claim", "claim-uid");
    let original_claim_uid = NativeOwnerReference {
        api_version: "extensions.agents.x-k8s.io/v1beta1", kind: "SandboxClaim",
        controller: Some(true), name: "other-claim", uid: "claim-uid",
    };
    let refused = cleanup_parent_controller_is_foreign(Some(original_claim_uid), true, "claim", "claim-uid");
    proof {
        reveal_strlit("other-pool"); reveal_strlit("other-pool-uid"); reveal_strlit("claim"); reveal_strlit("claim-uid");
    }
    assert(verified && !refused);
}

}
