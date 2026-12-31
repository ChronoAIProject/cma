verus! {

pub open spec fn numbered_claim_fence_rule(fields: ClaimFenceFields) -> bool {
    &&& fields.current@ == "$op_lease.op_fence"@
    &&& fields.claimed_current@ == "$workspace_operation_claim.op_fence"@
    &&& fields.admitted@ == "$op_lease.admitted_fence"@
    &&& fields.claimed_admitted@ == "$workspace_operation_claim.admitted_fence"@
    &&& fields.origin@ == "$workspace_operation_claim.originating_fence"@
}

pub open spec fn numbered_claim_labels_rule(labels: WorkspaceClaimLabels) -> bool {
    &&& labels.creating.0@ == "preparing"@
    &&& labels.creating.1@ == "create_workspace"@
    &&& labels.removing.0@ == "removing"@
    &&& labels.removing.1@ == "remove_workspace"@
    &&& labels.phases@[0]@ == "executing"@
    &&& labels.phases@[1]@ == "fencing_rollback"@
}

pub open spec fn numbered_live_claim_rule(fields: LiveClaimFields) -> bool {
    &&& fields.fences.0@ == "$workspace_operation_claim.work_fence"@
    &&& fields.fences.1@ == "$record.work.lease.fence"@
    &&& fields.holders.0@ == "$op_lease.owner_member"@
    &&& fields.holders.1@ == "$record.work.lease.holder"@
    &&& fields.expiry@ == "$op_lease.lease_until_ms"@
    &&& fields.clock@ == "$$NOW"@
}

}
