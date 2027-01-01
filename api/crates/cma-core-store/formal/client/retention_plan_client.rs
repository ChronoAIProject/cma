use cma_core_store::agent_log_storage::retention_plan::{
    first_sidecar, next_sidecar, probe_agent, scan, scan_step, ObservedSchema, ScanStep,
    SidecarStep,
};
use vstd::prelude::*;

verus! {

pub fn both_sandbox_shapes_and_all_segment_markers(id: &str) {
    let scan = scan(id);
    let ghost exact = scan.either@ == "$or"@ && scan.sandbox@ == id@
        && scan.owners@[0]@ == "sandbox_id"@ && scan.owners@[1]@ == "record.sandbox_id"@
        && scan.id@ == "_id"@ && scan.schema@ == "document_schema_version"@
        && scan.markers@[0]@ == "agent_log_format"@
        && scan.markers@[1]@ == "agent_log_incarnation"@
        && scan.markers@[2]@ == "agent_log_head_revision"@
        && scan.include == 1 && scan.batch == 16;
    assert(exact); // checks agent_log_retention_scan with retention_plan_client::both_sandbox_shapes_and_all_segment_markers in agent_log_strand_c::retention_uses_exact_scope_schema_markers_and_sidecar_order
}

pub fn retain_unless_unmarked_legacy_row_has_a_readable_id() {
    let id = Some("agent-a");
    let legacy = probe_agent(ObservedSchema::Missing, (false, false, false), id);
    let narrow = probe_agent(ObservedSchema::Int32(1), (false, false, false), id);
    let wide = probe_agent(ObservedSchema::Int64(1), (false, false, false), id);
    let marker = probe_agent(ObservedSchema::Int64(1), (false, false, true), id);
    let version = probe_agent(ObservedSchema::Int64(2), (false, false, false), id);
    let malformed = probe_agent(ObservedSchema::Other, (false, false, false), id);
    let unreadable = probe_agent(ObservedSchema::Missing, (false, false, false), None);
    let ghost exact = legacy == id && narrow == id && wide == id && marker.is_none()
        && version.is_none() && malformed.is_none() && unreadable.is_none();
    assert(exact); // checks agent_log_retention_row with retention_plan_client::retain_unless_unmarked_legacy_row_has_a_readable_id in agent_log_strand_c::retention_uses_exact_scope_schema_markers_and_sidecar_order
}

pub fn release_only_after_the_last_row_without_a_witness(id: &str) {
    let legacy = (ObservedSchema::Int64(1), (false, false, false), Some(id));
    let probe = scan_step(false, Some(legacy));
    let marked = scan_step(false, Some((ObservedSchema::Missing, (true, false, false), Some(id))));
    let witness = scan_step(true, None);
    let end = scan_step(false, None);
    let ghost exact = probe == ScanStep::Probe(id) && marked is Retain && witness is Retain
        && end is Release;
    assert(exact); // checks agent_log_retention_scan_step with retention_plan_client::release_only_after_the_last_row_without_a_witness in agent_log_encoding::retention_releases_only_after_the_last_row_without_a_witness
}

pub fn skip_only_global_policy_and_keep_the_first_witness() {
    let names: &[&str] = &["policy", "agent_log_heads", "agent_log_projections", "evidence"];
    let first = next_sidecar(names, 0, "policy", false);
    let second = next_sidecar(names, 2, "policy", false);
    let third = next_sidecar(names, 3, "policy", false);
    let done = next_sidecar(names, 4, "policy", false);
    let found = next_sidecar(names, 2, "policy", true);
    let ghost exact = (first matches SidecarStep::Probe { collection, field, projection, next }
        && collection@ == "agent_log_heads"@ && field@ == "_id"@
        && projection.0@ == "_id"@ && projection.1 == 1 && next == 2)
        && (second matches SidecarStep::Probe { collection, field, next, .. }
            && collection@ == "agent_log_projections"@ && field@ == "_id"@ && next == 3)
        && (third matches SidecarStep::Probe { collection, field, next, .. }
            && collection@ == "evidence"@ && field@ == "agent_id"@ && next == 4)
        && done is Complete && found is Keep;
    assert(exact); // checks agent_log_retention_step with retention_plan_client::skip_only_global_policy_and_keep_the_first_witness in agent_log_strand_c::retention_uses_exact_scope_schema_markers_and_sidecar_order
}

pub fn first_sidecar_checks_the_head_before_a_later_collection() {
    proof {
        reveal_strlit("agent_log_heads");
        reveal_strlit("evidence");
        reveal_strlit("policy");
    }
    let names: &[&str] = &["agent_log_heads", "evidence"];
    let first = first_sidecar(names, "policy");
    let empty = first_sidecar(&["policy"], "policy");
    let ghost head_first = first matches SidecarStep::Probe { collection, field, projection, next }
        && collection@ == "agent_log_heads"@ && field@ == "_id"@
        && projection.0@ == "_id"@ && projection.1 == 1 && next == 1;
    assert(head_first && empty is Complete); // checks agent_log_retention_first with retention_plan_client::first_sidecar_checks_the_head_before_a_later_collection in agent_log_strand_c::retention_starts_at_the_head_before_trying_other_sidecars
}

}
