verus! {

pub open spec fn due_workspace_lease_rule(schema: i64, shards: Seq<i32>, now: &str, result: DueLease) -> bool {
    &&& result.schema == schema
    &&& result.shards@ == shards
    &&& result.pending
    &&& result.ready_through@ == now@
    &&& (result.lease_options@[0] matches LeaseExpiry::Unleased(field)
        && field@ == "work_lease_expires_at"@)
    &&& (result.lease_options@[1] matches LeaseExpiry::Expired(field, comparison, through)
        && field@ == "work_lease_expires_at"@ && comparison@ == "$lte"@ && through@ == now@)
    &&& result.cutoff_comparison@ == "$lte"@
    &&& result.shard_membership@ == "$in"@
    &&& result.conjunction@ == "$and"@
    &&& result.alternative@ == "$or"@
    &&& result.existence@ == "$exists"@
    &&& result.preparation.0@ == "preparing"@
    &&& result.preparation.1@ == "create_workspace"@
    &&& result.removal.0@ == "removing"@
    &&& result.removal.1@ == "remove_workspace"@
    &&& result.orphan_status@ == "preparing"@
    &&& !result.orphan_operation_exists
    &&& result.orphan_next_fence == 1
    &&& result.orphan_attempts == 0
    &&& result.orphan_null_fields.0@ == "record.work.lease"@
    &&& result.orphan_null_fields.1@ == "record.work.prepare_recovery"@
    &&& result.orphan_null_fields.2@ == "record.resolved_commit"@
}

pub open spec fn due_workspace_order_rule(limit: u16, result: DueLeaseOrder) -> bool {
    &&& result.first.0@ == "work_ready_at"@
    &&& result.second.0@ == "_id"@
    &&& (result.first.1, result.second.1) == (1, 1)
    &&& result.limit as int == limit as int
}

pub open spec fn orphan_workspace_lease_rule(id: &str, revision: i64, result: OrphanLease) -> bool {
    &&& result.id@ == id@
    &&& result.revision == revision
    &&& result.projection.0@ == "op_lease"@
    &&& result.projection.1 == 1
}

pub open spec fn numbered_workspace_lease_rule<I, D>(id: I, binding: D, fences: LeaseFences, result: NumberedLease<I, D>) -> bool {
    &&& result.id == id
    &&& result.lease@ == "op_lease"@
    &&& result.claim@ == "workspace_operation_claim"@
    &&& result.target@ == "workspace_effect_target"@
    &&& result.clock@ == "$$NOW"@
    &&& result.clock_conversion@ == "$toLong"@
    &&& result.binding == binding
    &&& result.conjunction@ == "$and"@
    &&& result.comparison@ == "$eq"@
    &&& result.claim_fence@ == "$workspace_operation_claim.work_fence"@
    &&& result.previous == fences.previous
}

pub open spec fn numbered_workspace_write_rule<D>(operation: D, work_fence: i64, originating_fence: i64, expires_at: &str, result: NumberedLeaseWrite<D>) -> bool {
    &&& result.operation == operation
    &&& result.omit_from_claim@ == "lease_until_ms"@
    &&& (result.work_fence, result.originating_fence) == (work_fence, originating_fence)
    &&& result.work_expiry@ == expires_at@
    &&& result.record_expiry@ == expires_at@
}

}
