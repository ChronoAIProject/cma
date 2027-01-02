verus! {

use crate::memory_effect::memory_creation_result;

pub open spec fn memory_workspace_creation_result(workspace:&str, preparation:MemoryPreparation, incumbent:Option<&ActiveOpLease>, request:ClaimRequest, result:LeasePlan) -> bool {
    exists|id:String| #[trigger] memory_creation_result(preparation, incumbent, id, request, result)
        && id@ == "workspace:"@ + workspace@ + ":create"@
}

}
