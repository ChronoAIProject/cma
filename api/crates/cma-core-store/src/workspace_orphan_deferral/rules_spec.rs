use crate::work_claim_authority::rules::time_is;
use crate::workspace_numbered_renewal::rules::numbered_claim_labels_rule;
verus! {

pub open spec fn orphan_parent_rule(owner: &str, observed_owner: Option<&str>, result: OrphanParent) -> bool {
    &&& (result is Missing <==> observed_owner is None)
    &&& (result is Present <==> (observed_owner matches Some(actual) && actual@ == owner@))
    &&& (result is ForeignOwner <==> (observed_owner matches Some(actual) && actual@ != owner@))
}

pub open spec fn orphan_revision_rule(revision: i64, result: Option<i64>) -> bool {
    &&& (result is None <==> revision as int + 1 > i64::MAX)
    &&& (result matches Some(next) ==> next as int - revision as int == 1)
}

/// The stored operation at the write. `until` is its lease end when that is an integer.
pub struct StoredOperation {
    pub is_observed: bool,
    pub until: Option<int>,
    pub kind: Seq<char>,
}

pub struct StoredOrphan {
    pub status: Seq<char>,
    pub operation: Option<StoredOperation>,
    pub fields: Set<Seq<char>>,
}

pub open spec fn operation_deferred(wanted: DeferredOperation, row: StoredOrphan, now: int) -> bool {
    match wanted {
        DeferredOperation::Absent => row.operation is None,
        DeferredOperation::SameEnded { lease, pairs } => {
            row.operation matches Some(operation)
                && operation.is_observed
                && time_is(lease, operation.until, now)
                && ((row.status, operation.kind) == (pairs@[0].0@, pairs@[0].1@)
                    || (row.status, operation.kind) == (pairs@[1].0@, pairs@[1].1@))
        }
    }
}

pub open spec fn orphan_deferred(plan: DeferralPlan, row: StoredOrphan, now: int) -> bool {
    !row.fields.contains(plan.absent@[0]@) && !row.fields.contains(plan.absent@[1]@)
        && operation_deferred(plan.operation, row, now)
}

/// Defer only without a cleanup and only under the operation that was observed: none, or the same
/// one after its lease ended, a creation while preparing or a removal while removing.
pub open spec fn orphan_deferral_rule(operation_observed: bool, plan: DeferralPlan) -> bool {
    forall |row: StoredOrphan, now: int| #[trigger] orphan_deferred(plan, row, now) <==> (
        !row.fields.contains("channel_reuse_cleanup_execution"@)
        && !row.fields.contains("owned_workspace_cleanup_admission_v1"@)
        && match row.operation {
            None => !operation_observed,
            Some(operation) => operation_observed && operation.is_observed
                && (operation.until matches Some(until) && until <= now)
                && ((row.status == "preparing"@ && operation.kind == "create_workspace"@)
                    || (row.status == "removing"@ && operation.kind == "remove_workspace"@)),
        }
    )
}
}
