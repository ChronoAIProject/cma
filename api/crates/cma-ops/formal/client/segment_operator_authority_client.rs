use cma_ops::segment_operator_authority_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_segment_operator_inventory() {
    proof { reveal_strlit("gate"); reveal_strlit("admission"); }
    let read = segment_operator_inventory(SegmentAccess::GateRead, &["admission"], "gate", "admission");
    let write = segment_operator_inventory(SegmentAccess::GateWrite, &["admission", "gate"], "gate", "admission");
    let audit = segment_operator_inventory(SegmentAccess::Audit, &[], "gate", "admission");
    assert(read is Err && write is Ok && audit is Ok); // checks segment_operator_inventory_rule with segment_operator_authority_client::check_segment_operator_inventory in segment_operator_authority_boundary::gate_inventory_needs_both_registrations
}

pub fn check_segment_operator_collection_actions() {
    proof { reveal_strlit("heads"); reveal_strlit("segments"); reveal_strlit("audits"); reveal_strlit("projections"); reveal_strlit("evidence"); }
    let proof_only = segment_operator_collection_actions(SegmentAccess::ActiveProof, "evidence",
        SegmentCollectionNames { heads: "heads", segments: "segments", audits: "audits", projections: "projections", evidence: "evidence" });
    let audit = segment_operator_collection_actions(SegmentAccess::Audit, "audits",
        SegmentCollectionNames { heads: "heads", segments: "segments", audits: "audits", projections: "projections", evidence: "evidence" });
    let ghost proof_actions = proof_only@.map_values(|action: &str| action@);
    let ghost audit_actions = audit@.map_values(|action: &str| action@);
    assert(proof_actions =~= seq!["listIndexes"@] && audit_actions =~= seq!["listIndexes"@, "find"@, "insert"@, "update"@]); // checks segment_operator_collection_actions_rule with segment_operator_authority_client::check_segment_operator_collection_actions in segment_operator_authority_boundary::operator_roles_keep_exact_order_and_actions
}

pub fn check_segment_operator_role_plan() {
    let read = segment_operator_role_plan(SegmentAccess::GateRead, "erasure", "legacy", "active", "gate");
    let legacy = segment_operator_role_plan(SegmentAccess::LegacyAnswer, "erasure", "legacy", "active", "gate");
    let ghost read_grants = read.trailing@.map_values(|grant: SegmentGrant<'_>| segment_grant_view(grant));
    let ghost legacy_grants = legacy.trailing@.map_values(|grant: SegmentGrant<'_>| segment_grant_view(grant));
    assert(read.include_inventory && !legacy.include_inventory && read_grants.len() == 2 && read_grants[0].0 == "gate"@ && read_grants[0].1 == seq!["find"@] && legacy_grants.len() == 6 && legacy_grants[4].0 == "legacy"@ && legacy_grants[5].1 == seq!["listCollections"@]); // checks segment_operator_role_plan_rule with segment_operator_authority_client::check_segment_operator_role_plan in segment_operator_authority_boundary::operator_roles_keep_exact_order_and_actions
}

pub fn check_segment_operator_role_grants() {
    proof { reveal_strlit("heads"); reveal_strlit("segments"); reveal_strlit("audits"); reveal_strlit("projections"); reveal_strlit("evidence"); }
    let collections = SegmentRoleCollections { inventory: &["segments", "heads"], heads: "heads",
        segments: "segments", audits: "audits", projections: "projections", evidence: "evidence",
        deletion_records: "erasure", legacy_answers: "legacy", active_proofs: "active", writer_gate: "gate" };
    let audit = segment_operator_role_grants(SegmentAccess::Audit, &collections);
    let legacy = segment_operator_role_grants(SegmentAccess::LegacyAnswer, &collections);
    assert(audit.include_inventory && !legacy.include_inventory && audit.grants@.len() == 5 && audit.grants@[0].collection@ == "segments"@ && audit.grants@[1].collection@ == "heads"@ && audit.grants@[2].collection@ == "agents"@ && legacy.grants@.len() == 6 && legacy.grants@[0].collection@ == "agents"@); // checks segment_operator_role_grants_rule with segment_operator_authority_client::check_segment_operator_role_grants in segment_operator_authority_boundary::operator_roles_keep_exact_order_and_actions
}

pub fn check_segment_operator_exact_scope() {
    let isolated = segment_operator_exact_scope(false);
    let shared = segment_operator_exact_scope(true);
    assert(isolated && !shared); // checks segment_operator_exact_scope_rule with segment_operator_authority_client::check_segment_operator_exact_scope in segment_operator_authority_boundary::isolated_credentials_require_exact_grants_after_the_shared_minimum
}

pub fn check_segment_operator_exact_grant() {
    proof { reveal_strlit("fixture"); reveal_strlit("other"); reveal_strlit("gate"); reveal_strlit("find"); reveal_strlit("update"); }
    let grants = &[SegmentGrant { collection: "gate", actions: &["find"] }];
    proof {
        assert(grants@[0].actions@[0]@ == "find"@);
        assert(segment_operator_grant_matches(grants@[0], "gate", "find"));
        assert(exists |i:int| 0 <= i < grants@.len()
            && segment_operator_grant_matches(#[trigger] grants@[i], "gate", "find")) by {
            assert(grants@.len() == 1);
            assert(segment_operator_grant_matches(grants@[0], "gate", "find"));
        }
        assert(forall |i:int| 0 <= i < grants@.len()
            ==> !segment_operator_grant_matches(#[trigger] grants@[i], "gate", "update")) by {
            assert(grants@.len() == 1);
            assert(grants@[0].actions@.len() == 1);
        }
    }
    let exact = segment_operator_exact_grant(2, Some("fixture"), Some("gate"), "fixture", Some("find"), grants);
    let wide = segment_operator_exact_grant(3, Some("fixture"), Some("gate"), "fixture", Some("find"), grants);
    let foreign = segment_operator_exact_grant(2, Some("other"), Some("gate"), "fixture", Some("find"), grants);
    let write = segment_operator_exact_grant(2, Some("fixture"), Some("gate"), "fixture", Some("update"), grants);
    assert(exact && !wide && !foreign && !write); // checks segment_operator_exact_grant_rule with segment_operator_authority_client::check_segment_operator_exact_grant in segment_operator_authority_boundary::isolated_credentials_require_exact_grants_after_the_shared_minimum
}
}
