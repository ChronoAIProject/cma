mod receiver_failure_scope_client;
mod acp_correlation_plan_client;
mod acp_credit_diagnostic_client;
mod acp_credit_evidence_client;
mod acp_session_identity;
mod archive_attributes;
mod codex_config;
mod codex_recovery_redaction;
mod discovery_attempt;
mod hosted_identity_policy_client;
mod inspection_timing;
mod kube_request_fields_client;
mod legacy_home;
mod managed_context_receipt;
mod metadata_authority;
mod metadata_freshness;
mod metadata_token;
mod metric_controller;
mod native_allocation_dispatch;
mod native_allocation_rollback;
mod native_cleanup_inventory;
mod native_home_inventory;
mod native_claim_rollback;
mod native_pool_cleanup;
mod native_cleanup_pod_metadata;
mod native_capacity_admission;
mod native_capacity_model;
mod native_claim_inventory;
mod native_context;
mod native_file_read;
mod native_lifecycle;
mod native_claims;
mod native_reconciliation;
mod native_sandbox_census;
mod native_connection_retry;
mod native_home_recovery;
mod native_home_origin;
mod native_home_adoption;
mod native_pvc;
mod native_home_snapshot;
mod native_vct_recovery;
mod native_v2_cleanup;
mod native_pod_binding;
mod native_pod_tracking;
mod native_pool_association;
mod native_pool_runtime_admission;
mod native_pool_quantity;
#[path = "native_pool_spec_client.rs"]
mod native_pool_spec;
mod native_pool_trace;
mod observation_policy_client;
mod provider_metadata;
mod readiness_observation;
mod retiring_pod;
mod retirement_policy_client;
mod runtime_termination;
mod remote_config;
mod target_startup;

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

}

mod archive_socket;

mod codex_home_identity_client;
mod codex_home_plan_client;
mod codex_prepared_paths_client;
mod codex_prepared_adoption;
mod codex_filesystem;
mod codex_hosted_runtime;
mod codex_recovery;
mod provider_volumes;
mod home_native_recovery;
mod home_inventory;
mod home_creation;
mod home_finality_receipts;
mod idle_bootstrap;
mod receiver_incarnation;
mod native_exec;
mod relay_readiness_retry;
mod native_metrics;
mod pod_policy;

mod retained_metadata_receipt;
mod retained_output_identity;
mod runtime_stream_receiver;
mod runtime_stream;
mod resume_affinity;
mod resume_placement;

mod guarded_mutation;

mod credential_rotation;

mod memory_preparation;

mod ingress_routing;
mod acp_ownership;
mod attachment_upload;
mod tool_confirmation;

mod hosted_exchange;

mod prepared_agent_resources;

mod hosted_runtime_status;

mod hosted_hydration;

mod hosted_context;

mod hosted_home;

mod hosted_provider_tools;

mod hosted_provider_relay;

mod hosted_provider_binding;

mod hosted_reply;

mod hosted_runtime_decode;

mod hosted_observation;

mod hosted_sign_in;
mod hosted_ingress_components;

mod acp_handshake_settings_client;
mod protected_setup_client;
mod acp_provider_status_client;
mod acp_provider_failure_client;

mod hosted_open_notice;
mod hosted_capacity_proof;
mod hosted_provider_history;
mod hosted_acp_write;
mod hosted_acp_open_reply_loss;
mod hosted_acp_settings_support;
mod hosted_acp_declaration;
mod provider_model;
mod provider_identity;

mod native_runtime_upgrade;
mod pool_management_status;
mod pool_management_inventory;
mod pool_management_selection;
mod pool_management_target;
mod pool_management_plan;

mod monitoring_transport;

mod home_export_job_name;

mod home_export_job_shape;
mod home_export_phase;
mod home_export_pod_identity;

mod home_export_transfer_policy;

mod home_export_observation_policy;

mod home_snapshot_view_policy;
mod home_volume_identity_policy;
mod home_volume_store_policy;

mod home_snapshot_identity_policy;
mod home_snapshot_capture_progress;
mod home_view_lifecycle_policy;
mod home_export_job_release;
mod native_home_store;
mod runtime_dispatch_policy;
mod suspend_handoff_policy;
mod suspension_policy;

mod archive_directory;
mod archive_directory_observation;
mod archive_entry;
mod archive_metadata;
mod archive_private_file;
mod archive_read;
mod archive_tree_identity;
mod archive_tree_limits;

mod custody_body;
mod custody_bucket;
mod custody_object;
mod custody_permissions;
mod custody_request;
mod custody_upload;
mod custody_configuration;
mod custody_key;
mod custody_readback;

mod provider_http;
mod native_caller_witness_checks;
mod native_http_observation_checks;
mod native_status_checks;
mod native_http_exchange_checks;
mod hosted_link_checks;
mod hosted_transport_policy_checks;

mod pool_claim_admission;
mod pool_model_records;

#[path = "watch_ready_client.rs"]
mod watch_ready;
#[path = "watch_timing_client.rs"]
mod watch_timing;

mod claim_readiness;

#[path = "pool_claim_guard_client.rs"]
mod pool_claim_guard;

mod native_startup_termination;
mod startup_breaker_client;

#[path = "nonexecuting_policy_client.rs"]
mod nonexecuting_policy;

mod native_home_proof;
mod native_runtime_recovery;
#[path = "native_runtime_proof_client.rs"]
mod native_runtime_proof;

mod reclaimer_capture_scope;
mod reclaimer_capture_fields;
mod reclaimer_delete_failure;
mod reclaimer_confirmation;

mod sandbox_owner;

mod reclaimer_refresh;

mod provider_address_policy;

mod provider_attachment_scan;

mod provider_endpoint_policy;

mod retained_attachment_ready;

mod provider_control_http;

mod native_http_telemetry;

#[path = "assignment_transport_client.rs"]
mod assignment_transport;

#[path = "native_assignment_client.rs"]
mod native_assignment;

#[path = "reflector_cache_client.rs"]
mod reflector_cache;
#[path = "reflector_watch_client.rs"]
mod reflector_watch;

mod native_funding;
mod native_sandbox_model;
mod native_pool_discovery;

mod attachment_order_policy;

mod link_registration_policy;

mod attachment_discovery_policy;

mod provider_open_policy;

mod provider_desktop_policy;

mod provider_binding_control;

mod hosted_ownership_retry;

mod hosted_receiver_selection;

mod hosted_ownership_recovery;

mod native_session_admission;

mod stale_turn_transport;

mod context_goal_policy;
mod retained_json_policy;
mod managed_context_policy;

mod hosted_access;
mod native_static_network_policy;
mod native_home_annotation_patch;
mod native_home_annotation_watch;

mod native_runtime_rendering;
mod native_v2_claim_ownership;
mod startup_timing;

mod deployment_policy;
mod backend_policy;
mod control_correlation_policy;
mod control_correlation_policy_one_answer;
mod install_request_framing;
mod deployment_route_policy;
mod deployment_route_policy_one_answer;
mod retained_deployment_policy;
mod deployment_metadata_policy;
mod deployment_metadata_policy_one_answer;
mod provider_fingerprint_framing;
mod runtime_route_policy;
mod update_capture;
mod update_capture_one_answer;
mod tool_binding;
mod tool_binding_one_answer;
mod memory_authority_policy;
mod memory_authority_policy_one_answer;
mod acp_evidence;
mod permission_retention_policy;

mod output_json_budget_policy;

mod acp_shared_policy;

mod acp_mutex_policy;


mod acp_watch_policy;

mod subscription_policy;

mod acp_split_policy;

mod context_refresh_mode;

mod acp_socket_policy;

mod acp_identity_policy;

mod acp_typed_policy;

mod acp_inbound_policy;

mod acp_ingress_policy;
mod managed_context_relocation_policy;

mod snapshot_export;
mod snapshot_order;
mod snapshot_conversation_set;

mod home_port_client;

mod create_allocation_client;

mod deployment_adoption_client;

mod released_runtime_client;

mod acp_choice_refusal;

mod acp_handshake;

mod acp_loaded_choices;

mod acp_settings;
