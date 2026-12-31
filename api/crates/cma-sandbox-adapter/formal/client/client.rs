mod aborted_cleanup;
mod hosted_capacity_proof;
mod hosted_ownership_acknowledgement;
mod hosted_provider_identity;
mod released_runtime_client;

#[path = "receiver_renewal_client.rs"]
mod receiver_renewal;

use cma_sandbox_adapter::{
    classify_scheduler_reason, complete_spans_prefix, digit_end_rule, dot_end_rule,
    first_marker_rule, labels_prefix, matches_edge, native_pool_write_parts, native_pool_write_rule,
    no_comma, normalized_clause_text, record_class, scheduler_class_step, scheduler_edge_rule,
    scheduler_reason_rule, scheduler_reason_text_rule, scheduler_spans_rule, summary_header_end,
    trim_left_rule, trim_right_rule, Edge,
};
use vstd::prelude::*;

mod archive_attributes;
mod archive_attribute_names;
mod archive_private_file;
mod retained_output_identity;
mod snapshot_native;
mod snapshot_export;
mod home_receipt;

verus! {

use cma_sandbox_adapter::{
    allocation_create_action, create_disposition, AllocationCreateAction, CreateDisposition,
    CreateEvidence, CreatePolicy,
};

pub fn check_create_disposition(policy: CreatePolicy, evidence: CreateEvidence) {
    let outcome = create_disposition(policy, evidence);
    assert((outcome is NotSent) == (evidence is FailedConnect || evidence is FailedBeforeDispatch));
    assert((outcome is Applied) == (evidence is Applied));
}

pub fn create_disposition_literals() {
    let connect = create_disposition(CreatePolicy::Pool, CreateEvidence::FailedConnect);
    assert(connect is NotSent);
    let auth = create_disposition(CreatePolicy::Allocation, CreateEvidence::FailedBeforeDispatch);
    assert(auth is NotSent);
    let timed_out = create_disposition(CreatePolicy::Pool, CreateEvidence::Status { code: 408, reason: "Timeout" });
    assert(timed_out is Unanswered); // checks create_disposition_rule with create_disposition_literals in native_create_preserves_definitive_evidence
    let reset = create_disposition(CreatePolicy::Allocation, CreateEvidence::OtherFailure);
    assert(reset is Unanswered);
    let refused = create_disposition(CreatePolicy::Allocation, CreateEvidence::Status { code: 409, reason: "AlreadyExists" });
    assert(refused is Refused);
    let inconsistent = create_disposition(CreatePolicy::Allocation, CreateEvidence::Status { code: 409, reason: "Conflict" });
    assert(inconsistent is Unanswered);
}

pub fn check_allocation_create_action(disposition: CreateDisposition, attempt: u8, limit: u8) {
    let action = allocation_create_action(disposition, attempt, limit);
    assert((action is Repeat) == (disposition is NotSent && 1 <= attempt && attempt < limit));
    assert((action is Keep) == (disposition is Unanswered));
    if let AllocationCreateAction::Repeat { next_attempt } = action {
        assert(next_attempt as int == attempt as int + 1 && next_attempt <= limit);
    }
}

pub fn allocation_create_action_literals() {
    let before_limit = allocation_create_action(CreateDisposition::NotSent, 2, 3);
    assert(before_limit == AllocationCreateAction::Repeat { next_attempt: 3 });
    let exhausted = allocation_create_action(CreateDisposition::NotSent, 3, 3);
    assert(exhausted is Settle); // checks allocation_create_action_rule with allocation_create_action_literals in allocation_repeats_only_unsent_creates_with_attempts_left
    let uncertain = allocation_create_action(CreateDisposition::Unanswered, 1, 3);
    assert(uncertain is Keep);
    let applied = allocation_create_action(CreateDisposition::Applied, 1, 3);
    assert(applied is Settle);
    let refused = allocation_create_action(CreateDisposition::Refused, 1, 3);
    assert(refused is Settle);
}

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

pub fn check_scheduler_taint_reason(reason: &str) {
    use cma_sandbox_adapter::matches_untolerated_taint;
    use vstd::string::StringSliceAdditionalSpecFns;
    let matched = matches_untolerated_taint(reason);
    let ghost legacy = b"node(s) had untolerated taint {"@;
    let ghost bytes = reason.spec_bytes();
    let ghost braced = bytes.len() >= legacy.len() && forall |i: int|
        0 <= i < legacy.len() ==> bytes[i] == #[trigger] legacy[i];
    let ghost current = reason@ == "node(s) had untolerated taint(s)"@;
    assert(matched == (braced || current)); // checks scheduler_taint_reason_rule with check_scheduler_taint_reason in scheduler_taint_reasons_match_kubernetes_formats

    let plural = matches_untolerated_taint("node(s) had untolerated taint(s)");
    let empty = matches_untolerated_taint("");
    proof {
        reveal_strlit("node(s) had untolerated taint(s)");
        reveal_strlit("");
        assert("".spec_bytes().len() == 0);
    }
    assert(plural);
    assert(!empty);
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

pub fn check_inventory_identity_count(count: usize) {
    use cma_sandbox_adapter::inventory_identity_count_allowed;
    let actual = inventory_identity_count_allowed(count);
    assert(actual == (count < 10_001)); // checks inventory_identity_count_rule with check_inventory_identity_count in cleanup_watch::claim_inventory_preserves_identity_limit_and_checkpoint
    let last = inventory_identity_count_allowed(10_000);
    let first_refused = inventory_identity_count_allowed(10_001);
    assert(last && !first_refused);
}

pub fn check_inventory_claim_record(owner: Option<&str>, deployment: &str, annotation: Option<&str>) {
    use cma_sandbox_adapter::{inventory_claim_record, InventoryClaimRecord};
    use vstd::string::StringSliceAdditionalSpecFns;
    let result = inventory_claim_record(owner, deployment, annotation);
    let ghost exact = if owner.is_none() || owner->Some_0@ != deployment@ {
        result is Foreign
    } else if annotation.is_none() || annotation->Some_0.spec_bytes().len() > 131_072 {
        result is Missing
    } else {
        match result {
            InventoryClaimRecord::Decode(record) => annotation == Some(record),
            _ => false,
        }
    };
    assert(exact); // checks inventory_claim_record_rule with check_inventory_claim_record in cleanup_watch::claim_inventory_reads_only_bounded_owned_records
    assert(owner.is_some() && owner->Some_0@ == deployment@ && annotation.is_some()
        && annotation->Some_0.spec_bytes().len() == 131_072 ==> result is Decode);
    assert(owner.is_some() && owner->Some_0@ == deployment@ && annotation.is_some()
        && annotation->Some_0.spec_bytes().len() == 131_073 ==> result is Missing);

    let retained = inventory_claim_record(Some("owner"), "owner", Some(""));
    let absent = inventory_claim_record(Some("owner"), "owner", None);
    let foreign = inventory_claim_record(Some("other"), "owner", Some(""));
    proof {
        reveal_strlit("owner");
        reveal_strlit("other");
        reveal_strlit("");
        assert("".spec_bytes().len() == 0);
    }
    assert(match retained {
        InventoryClaimRecord::Decode(record) => record == "",
        _ => false,
    });
    assert(absent is Missing);
    assert(foreign is Foreign);
}

pub fn check_inventory_page_version(retained: Option<&str>, observed: Option<&str>) {
    use cma_sandbox_adapter::inventory_page_version;
    let result = inventory_page_version(retained, observed);
    let ghost exact = if observed.is_none() || observed->Some_0@.len() == 0 {
        result.is_err() && result->Err_0 is MissingVersion
    } else if retained.is_some() && retained->Some_0@ != observed->Some_0@ {
        result.is_err() && result->Err_0 is ChangedVersion
    } else {
        result.is_ok() && observed == Some(result->Ok_0)
    };
    assert(exact); // checks inventory_page_version_rule with check_inventory_page_version in cleanup_watch::claim_inventory_keeps_its_checkpoint_after_page_refusal

    let first = inventory_page_version(None, Some("7"));
    let changed = inventory_page_version(Some("7"), Some("8"));
    let empty = inventory_page_version(Some("7"), Some(""));
    proof {
        reveal_strlit("7");
        reveal_strlit("8");
        reveal_strlit("");
    }
    assert(first.is_ok() && first->Ok_0 == "7");
    assert(changed.is_err() && changed->Err_0 is ChangedVersion);
    assert(empty.is_err() && empty->Err_0 is MissingVersion);
}

pub fn check_inventory_page_token(observed: Option<&str>) {
    use cma_sandbox_adapter::inventory_page_token;
    use vstd::string::StringSliceAdditionalSpecFns;
    let result = inventory_page_token(observed);
    let ghost exact = if observed.is_none() || observed->Some_0.spec_bytes().len() == 0 {
        result.is_ok() && result->Ok_0.is_none()
    } else if observed->Some_0.spec_bytes().len() <= 16_384 {
        result.is_ok() && result->Ok_0 == observed
    } else {
        result.is_err() && result->Err_0 is DidNotAdvance
    };
    assert(exact); // checks inventory_page_token_rule with check_inventory_page_token in cleanup_watch::claim_inventory_keeps_its_checkpoint_after_page_refusal
    assert(observed.is_some() && observed->Some_0.spec_bytes().len() == 16_384
        ==> result.is_ok() && result->Ok_0 == observed);
    assert(observed.is_some() && observed->Some_0.spec_bytes().len() == 16_385
        ==> result.is_err() && result->Err_0 is DidNotAdvance);

    let continued = inventory_page_token(Some("a"));
    let finished = inventory_page_token(Some(""));
    proof {
        reveal_strlit("a");
        reveal_strlit("");
        assert("a"@ =~= seq!['a']);
        assert(('a' as u32) == 97);
        assert((97u32 & 127u32) == 97u32) by (bit_vector);
        assert(vstd::utf8::encode_utf8(seq!['a']) =~= seq![b'a']) by (compute);
        assert("".spec_bytes().len() == 0);
    }
    assert(continued.is_ok() && continued->Ok_0 == Some("a"));
    assert(finished.is_ok() && finished->Ok_0.is_none());
}

pub fn check_inventory_page_progress(retained: &[String], observed: &str, pages: usize) {
    use cma_sandbox_adapter::inventory_page_progress;
    let result = inventory_page_progress(retained, observed, pages);
    let ghost repeated_token = exists |i: int| 0 <= i < retained@.len()
        && (#[trigger] retained@[i])@ == observed@;
    let ghost exact = if repeated_token {
        result.is_err() && result->Err_0 is DidNotAdvance
    } else if pages < 100 {
        result.is_ok()
    } else {
        result.is_err() && result->Err_0 is PageBound
    };
    assert(exact); // checks inventory_page_progress_rule with check_inventory_page_progress in cleanup_watch::claim_inventory_keeps_its_checkpoint_after_page_refusal

    let continued = inventory_page_progress(&[], "page", 99);
    let page_bound = inventory_page_progress(&[], "page", 100);
    let mut token = String::new();
    token.push_str("page");
    let mut prior = Vec::new();
    prior.push(token);
    proof {
        reveal_strlit("page");
        assert(exists |i: int| 0 <= i < prior@.len()
            && (#[trigger] prior@[i])@ == "page"@) by {
            assert(prior@.len() == 1);
            assert(prior@[0]@ == "page"@);
        };
    }
    let repeated = inventory_page_progress(&prior, "page", 100);
    assert(continued.is_ok());
    assert(page_bound.is_err() && page_bound->Err_0 is PageBound);
    assert(repeated.is_err() && repeated->Err_0 is DidNotAdvance);
}

spec fn cleanup_member_label_bytes(bytes: Seq<u8>) -> bool {
    let end = bytes.len() as int - 1;
    0 < bytes.len() < 64 && forall |i: int| 0 <= i < bytes.len() ==>
        b'0' <= #[trigger] bytes[i] <= b'9' || b'a' <= bytes[i] <= b'z'
        || (0 < i < end && bytes[i] == b'-')
}

pub fn check_cleanup_member_owner(
    member: cma_sandbox_adapter::ObservedCleanupMember<'_>,
    namespace: &str,
    claim_name: &str,
    claim_uid: &str,
) {
    use cma_sandbox_adapter::{cleanup_member_owned, NativeOwnerReference, ObservedCleanupMember};
    use vstd::string::StringSliceAdditionalSpecFns;
    let ghost sandbox = match member.resource {
        Some((version, kind)) => (version@, kind@) == ("agents.x-k8s.io/v1beta1"@, "Sandbox"@),
        None => false,
    };
    let ghost controller = member.owners@.len() == 1 && {
        let owner = member.owners@[0];
        (owner.api_version@, owner.kind@, owner.name@, owner.uid@, owner.controller)
            == ("extensions.agents.x-k8s.io/v1beta1"@, "SandboxClaim"@, claim_name@, claim_uid@, Some(true))
    };
    let ghost name = member.name.spec_bytes();
    let ghost uid = member.uid->Some_0.spec_bytes();
    let ghost exact = sandbox && controller && member.namespace.is_some()
        && member.namespace->Some_0@ == namespace@ && member.resource_version.is_some()
        && member.resource_version->Some_0@.len() > 0 && member.uid.is_some()
        && cleanup_member_label_bytes(name) && cleanup_member_label_bytes(uid);
    let owned = cleanup_member_owned(member, namespace, claim_name, claim_uid);
    assert(owned == exact); // checks cleanup_member_owner_rule with check_cleanup_member_owner in cleanup_watch::cleanup_plan_keeps_original_member_and_storage_authority

    let owners = [NativeOwnerReference {
        api_version: "extensions.agents.x-k8s.io/v1beta1",
        kind: "SandboxClaim",
        name: "claim",
        uid: "claim-uid",
        controller: Some(true),
    }];
    let yes = cleanup_member_owned(ObservedCleanupMember {
        namespace: Some("test"),
        resource: Some(("agents.x-k8s.io/v1beta1", "Sandbox")),
        name: "a",
        uid: Some("a"),
        resource_version: Some("7"),
        owners: &owners,
    }, "test", "claim", "claim-uid");
    let no_owner = cleanup_member_owned(ObservedCleanupMember {
        namespace: Some("test"),
        resource: Some(("agents.x-k8s.io/v1beta1", "Sandbox")),
        name: "a",
        uid: Some("a"),
        resource_version: Some("7"),
        owners: &[],
    }, "test", "claim", "claim-uid");
    proof {
        reveal_strlit("a");
        reveal_strlit("7");
        assert("a"@ =~= seq!['a']);
        assert(('a' as u32) == 97);
        assert((97u32 & 127u32) == 97u32) by (bit_vector);
        assert(vstd::utf8::encode_utf8(seq!['a']) =~= seq![b'a']) by (compute);
    }
    assert(yes);
    assert(!no_owner);
}

pub fn check_cleanup_member_action<T>(observed_uid: Option<&str>, retained_uid: &str, deletion_timestamp: Option<&T>) {
    use cma_sandbox_adapter::cleanup_member_action;
    let action = cleanup_member_action(observed_uid, retained_uid, deletion_timestamp);
    let ghost requires_replacement = observed_uid.is_none() || observed_uid->Some_0@ != retained_uid@;
    let ghost exact = if requires_replacement {
        action is Replaced
    } else if deletion_timestamp.is_some() {
        action is AlreadyTerminating
    } else {
        action is Delete
    };
    assert(exact); // checks cleanup_member_action_rule with check_cleanup_member_action in cleanup_watch::cleanup_reread_fences_member_delete

    let timestamp = 1u8;
    let replaced = cleanup_member_action(Some("new"), "original", Some(&timestamp));
    let terminating = cleanup_member_action(Some("original"), "original", Some(&timestamp));
    let live = cleanup_member_action::<u8>(Some("original"), "original", None);
    proof {
        reveal_strlit("new");
        reveal_strlit("original");
    }
    assert(replaced is Replaced);
    assert(terminating is AlreadyTerminating);
    assert(live is Delete);
}

pub fn check_direct_pod_disposition(
    namespace: Option<&str>, expected_namespace: &str, uid: Option<&str>,
    captured_uid: Option<&str>, owner_uids: &[&str], member_uid: &str,
) {
    use cma_sandbox_adapter::direct_pod_disposition;
    let actual = direct_pod_disposition(namespace, expected_namespace, uid, captured_uid, owner_uids, member_uid);
    let ghost no_owner = forall |i: int| 0 <= i < owner_uids.len()
        ==> (#[trigger] owner_uids@[i])@ != member_uid@;
    let ghost exact = if namespace.is_none() || namespace->Some_0@ != expected_namespace@ {
        actual is OutsideNamespace
    } else if uid.is_some() && captured_uid.is_some() && uid->Some_0@ == captured_uid->Some_0@ {
        actual is Captured
    } else if no_owner {
        actual is Unrelated
    } else {
        actual is MemberOwned
    };
    assert(exact); // checks direct_pod_disposition_rule with check_direct_pod_disposition in cleanup_watch::retirement_receipt_requires_direct_pod_absence

    let owners = ["other", "member"];
    let foreign = direct_pod_disposition(Some("other"), "ns", Some("pod"), Some("pod"), &owners, "member");
    let predecessor = direct_pod_disposition(Some("ns"), "ns", Some("pod"), Some("pod"), &owners, "member");
    let successor = direct_pod_disposition(Some("ns"), "ns", Some("new"), Some("pod"), &owners, "member");
    let missing = direct_pod_disposition(Some("ns"), "ns", None, None, &["other"], "member");
    proof {
        reveal_strlit("other");
        reveal_strlit("ns");
        reveal_strlit("pod");
        reveal_strlit("new");
        reveal_strlit("member");
    }
    assert(foreign is OutsideNamespace);
    assert(predecessor is Captured);
    assert(successor is MemberOwned);
    assert(missing is Unrelated);
}

pub fn check_direct_pod_absence_version(observed: Option<&str>) {
    use cma_sandbox_adapter::direct_pod_absence_version;
    let version = direct_pod_absence_version(observed);
    let ghost exact = match observed {
        Some(found) if found@.len() != 0 && found@ != "0"@ => version == found,
        _ => version == "absent-get",
    };
    assert(exact); // checks direct_pod_absence_version_rule with check_direct_pod_absence_version in cleanup_watch::retirement_receipt_requires_direct_pod_absence

    let missing = direct_pod_absence_version(None);
    let special = direct_pod_absence_version(Some("0"));
    let opaque = direct_pod_absence_version(Some("00"));
    proof {
        reveal_strlit("0");
        reveal_strlit("00");
    }
    assert(missing == "absent-get" && special == "absent-get" && opaque == "00");
}

}
