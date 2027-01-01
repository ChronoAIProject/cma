use cma::store::account_erasure::{
    inventory_set::InventorySet,
    ownership_rules::{
        live_owner_read, owner_protection, root_protection, row_protection, sidecar_owner_read,
        SidecarCandidate, SidecarIds,
    },
};
use vstd::prelude::*;

verus! {

fn documents_read_both_columns_and_live_bindings_require_an_owner() {
    let document = live_owner_read(InventorySet::Documents);
    let binding = live_owner_read(InventorySet::Bindings);
    let launch = live_owner_read(InventorySet::Launches);
    let profile = live_owner_read(InventorySet::AgentProfiles);
    let ghost document_fields = document matches Some(read) && read.collection == "cma_document_artifacts" && read.owner_path == "owner_subject" && read.audit_owner_path == Some("audit_owner_subject") && !read.require_owner;
    let ghost binding_fields = binding matches Some(read) && read.collection == "provider_bindings" && read.owner_path == "record.owner" && read.audit_owner_path is None && read.require_owner;
    let ghost launch_fields = launch matches Some(read) && read.collection == "trigger_launches" && read.owner_path == "owner" && read.audit_owner_path is None && read.require_owner;
    assert(document_fields && binding_fields && launch_fields && profile is None); // checks erasure_live_owner_read_rule with documents_read_both_columns_and_live_bindings_require_an_owner in store::account_erasure::ownership_rules_tests::live_inventory_classes_use_their_exact_owner_read
}

fn missing_agents_and_both_binding_columns_drive_the_sidecar_reads() {
    let observations = [
        SidecarCandidate { id: "agent-a", has_live_record: false },
        SidecarCandidate { id: "agent-b", has_live_record: true },
        SidecarCandidate { id: "agent-c", has_live_record: false },
    ];
    let agents = sidecar_owner_read(InventorySet::Agents, &observations);
    let live = sidecar_owner_read(InventorySet::Agents, &[observations[1]]);
    let empty = sidecar_owner_read(InventorySet::Agents, &[]);
    let launch = sidecar_owner_read(InventorySet::Launches, &[]);
    let binding = sidecar_owner_read(InventorySet::Bindings, &[]);
    let document = sidecar_owner_read(InventorySet::Documents, &observations);
    let ghost agents_exact = &agents matches Some(plan) && plan.collection == "agent_creation_provenance" && plan.owner_path == "record.owner.subject" && (&plan.ids matches SidecarIds::Missing { field, ids } && *field == "_id" && ids@.len() == 3 && ids@[0] == Some("agent-a") && ids@[1] is None && ids@[2] == Some("agent-c"));
    let ghost launch_exact = &launch matches Some(plan) && plan.collection == "trigger_launch_input_protocols" && plan.owner_path == "owner" && (&plan.ids matches SidecarIds::Requested { field } && *field == "_id");
    let ghost binding_exact = &binding matches Some(plan) && plan.collection == "binding_conversations" && plan.owner_path == "record.owner" && (&plan.ids matches SidecarIds::Either { primary, secondary } && *primary == "binding_id" && *secondary == "record.binding_id");
    assert(agents_exact && launch_exact && binding_exact && live is None && empty is None && document is None); // checks erasure_sidecar_owner_read_rule with missing_agents_and_both_binding_columns_drive_the_sidecar_reads in store::account_erasure::ownership_rules_tests::sidecar_read_retains_missing_agents_and_both_binding_paths
}

fn an_organization_protects_before_the_lineage_read() {
    let organization = row_protection(true, None);
    let read = row_protection(false, None);
    let last = row_protection(false, Some(&[false, false, true]));
    let first = row_protection(false, Some(&[true, false]));
    let clear = row_protection(false, Some(&[false, false]));
    let empty = row_protection(false, Some(&[]));
    assert(organization is Protect && read is ReadLineage && first is Protect && last is Protect && clear is Unprotected && empty is Unprotected); // checks erasure_row_protection_rule with an_organization_protects_before_the_lineage_read in store::account_erasure::ownership_rules_tests::an_organization_target_protects_without_a_lineage_read
}

fn all_owners_are_checked_and_only_required_absence_protects() {
    let missing_optional = owner_protection("member", &[], false);
    let missing_required = owner_protection("member", &[], true);
    let own_set: &[&str] = &["member", "member"];
    let foreign_set: &[&str] = &["member", "other"];
    let own = owner_protection("member", own_set, true);
    let foreign = owner_protection("member", foreign_set, false);
    assert(own_set@.len() == 2 && foreign_set@.len() == 2);
    assert forall |i: int| 0 <= i < own_set@.len() implies #[trigger] own_set@[i]@ == "member"@ by {
        assert(i == 0 || i == 1);
    }
    assert(foreign_set@[1]@ != "member"@);
    assert(!missing_optional && missing_required && !own && foreign); // checks erasure_owner_protection_rule with all_owners_are_checked_and_only_required_absence_protects in store::account_erasure::ownership_rules_tests::a_second_foreign_owner_protects_the_live_row
}

fn an_organization_precedes_the_actual_foreign_owner() {
    let organization = root_protection("member", Some("organization"), Some("other"));
    let foreign = root_protection("member", None, Some("other"));
    let missing = root_protection("member", None, None);
    let own = root_protection("member", Some("person"), Some("member"));
    assert(organization is Organization && foreign is Foreign && missing is Unprotected && own is Unprotected); // checks erasure_root_protection_rule with an_organization_precedes_the_actual_foreign_owner in store::account_erasure::ownership_rules_tests::a_root_distinguishes_organization_foreign_and_missing_owner
}

}
