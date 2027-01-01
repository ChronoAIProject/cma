use cma_core_store::workspace_numbered_renewal::{
    live_workspace_operation_claim, operation_binding_matches, renewal_documents,
};
use mongodb::bson::{doc, Bson, DateTime};

#[test]
fn binding_matches_exact_numbered_and_ordinary_custody() {
    let origin = |field| {
        doc! {"$and": [
            {"$in":[{"$type":field},["int","long"]]},
            {"$gt":[field,0_i64]},
            {"$lte":[field,"$op_lease.op_fence"]},
        ]}
    };
    let fence = doc! {"$and":[
        {"$in":[{"$type":"$op_lease.op_fence"},["int","long"]]},
        {"$in":[{"$type":"$workspace_operation_claim.op_fence"},["int","long"]]},
        {"$gt":["$op_lease.op_fence",0_i64]},
        {"$eq":["$op_lease.op_fence","$workspace_operation_claim.op_fence"]},
        origin("$workspace_operation_claim.originating_fence"),
        {"$eq":[{"$ifNull":["$op_lease.admitted_fence","$op_lease.op_fence"]},"$workspace_operation_claim.originating_fence"]},
        {"$or":[
            {"$and":[
                {"$eq":[{"$type":"$op_lease.admitted_fence"},"missing"]},
                {"$eq":[{"$type":"$workspace_operation_claim.admitted_fence"},"missing"]},
            ]},
            {"$and":[origin("$op_lease.admitted_fence"),origin("$workspace_operation_claim.admitted_fence"),
                {"$eq":["$op_lease.admitted_fence","$workspace_operation_claim.admitted_fence"]},
            ]},
        ]},
    ]};
    let binding = doc! {"$and":[
        {"$eq":[{"$type":"$op_lease"},"object"]},
        {"$eq":[{"$type":"$workspace_operation_claim"},"object"]},
        {"$in":[{"$type":"$op_lease.lease_until_ms"},["int","long"]]},
        {"$in":[{"$type":"$op_lease.deadline_at_ms"},["int","long"]]},
        {"$in":[{"$type":"$workspace_operation_claim.deadline_at_ms"},["int","long"]]},
        {"$in":[{"$type":"$workspace_operation_claim.work_fence"},["int","long"]]},
        {"$eq":[{"$type":"$op_lease.op_id"},"string"]},
        {"$ne":["$op_lease.op_id",""]},
        {"$eq":["$op_lease.op_id","$workspace_operation_claim.op_id"]},
        {"$eq":["$op_lease.op_kind","$workspace_operation_claim.op_kind"]},
        {"$or":[
            {"$and":[{"$eq":["$status","preparing"]},{"$eq":["$op_lease.op_kind","create_workspace"]}]},
            {"$and":[{"$eq":["$status","removing"]},{"$eq":["$op_lease.op_kind","remove_workspace"]}]},
        ]},
        fence,
        {"$eq":["$op_lease.owner_member","$workspace_operation_claim.owner_member"]},
        {"$eq":["$op_lease.phase","$workspace_operation_claim.phase"]},
        {"$in":["$op_lease.phase",["executing","fencing_rollback"]]},
        {"$eq":["$op_lease.deadline_at_ms","$workspace_operation_claim.deadline_at_ms"]},
        {"$gt":["$workspace_operation_claim.work_fence",0_i64]},
    ]};
    assert_eq!(operation_binding_matches(), binding);
    assert_eq!(
        live_workspace_operation_claim(),
        doc! {"$and":[
            binding,
            {"$eq":["$workspace_operation_claim.work_fence","$record.work.lease.fence"]},
            {"$eq":["$op_lease.owner_member","$record.work.lease.holder"]},
            {"$gt":["$op_lease.lease_until_ms",{"$toLong":"$$NOW"}]},
        ]}
    );
}

#[test]
fn a_renewal_keeps_its_exact_conditions_and_both_deadlines() {
    let requested = DateTime::from_millis(90_000);
    let next = doc! {"$add":[{"$toLong":"$$NOW"},15_000_i64]};
    let until = doc! {"$dateToString":{
        "format":"%Y-%m-%dT%H:%M:%SZ",
        "date":{"$min":[
            {"$max":[{"$convert":{"input":"$work_lease_expires_at","to":"date","onError":Bson::Null,"onNull":Bson::Null}},requested]},
            {"$toDate":next.clone()},
        ]},
        "timezone":"UTC",
    }};
    let (gates, update) = renewal_documents(requested, 15_000);
    assert_eq!(
        gates,
        [
            doc! {"$lte":["$op_lease.lease_until_ms",next.clone()]},
            doc! {"$gt":[requested,"$$NOW"]},
            doc! {"$gt":[until.clone(),{"$dateToString":{
                "date":"$$NOW","format":"%Y-%m-%dT%H:%M:%SZ","timezone":"UTC",
            }}]},
        ]
        .map(Bson::Document)
    );
    assert_eq!(
        update,
        doc! {
            "op_lease.lease_until_ms":next,
            "work_lease_expires_at":until.clone(),
            "record.work.lease.expires_at":until,
        }
    );
}
