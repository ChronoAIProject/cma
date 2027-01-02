use cma_operation_runner::{fenced_timeout::create_workspace_memory_creation::*, memory_effect::MemoryPreparation, writer::{ClaimRequest,LeasePlan}};
use cma_sandbox_domain::lease::{ActiveOpLease,lease_facts};
use vstd::prelude::*;

verus! {

pub fn check_memory_workspace_creation(live:&ActiveOpLease, expired:&ActiveOpLease, wrong_kind:&ActiveOpLease, overflow:&ActiveOpLease)
    requires lease_facts(live).1 is CreateWorkspace, lease_facts(live).4 == "member"@,
        lease_facts(live).5 > 1000,
        lease_facts(expired).1 is CreateWorkspace, lease_facts(expired).4 == "member"@,
        lease_facts(expired).2 < i64::MAX, lease_facts(expired).5 <= i64::MAX - 5000,
        lease_facts(wrong_kind).1 is RemoveWorkspace,
        lease_facts(overflow).1 is CreateWorkspace, lease_facts(overflow).4 == "member"@,
        lease_facts(overflow).2 == i64::MAX, lease_facts(overflow).5 <= i64::MAX - 5000,
{
    let first=memory_workspace_creation("wks_first",MemoryPreparation {preparing:true,resolved_commit_present:false,prepare_recovery_present:false,attempts:0,work_lease_present:false,next_work_fence:1},None,ClaimRequest {holder:"member".to_owned(),now_ms:1000});
    let blocked=memory_workspace_creation("wks_first",MemoryPreparation {preparing:true,resolved_commit_present:false,prepare_recovery_present:false,attempts:0,work_lease_present:true,next_work_fence:1},None,ClaimRequest {holder:"member".to_owned(),now_ms:1000});
    let bad_preparing=memory_workspace_creation("wks_first",MemoryPreparation {preparing:false,resolved_commit_present:false,prepare_recovery_present:false,attempts:0,work_lease_present:false,next_work_fence:1},None,ClaimRequest {holder:"member".to_owned(),now_ms:1000});
    let bad_resolved_commit_present=memory_workspace_creation("wks_first",MemoryPreparation {preparing:true,resolved_commit_present:true,prepare_recovery_present:false,attempts:0,work_lease_present:false,next_work_fence:1},None,ClaimRequest {holder:"member".to_owned(),now_ms:1000});
    let bad_prepare_recovery_present=memory_workspace_creation("wks_first",MemoryPreparation {preparing:true,resolved_commit_present:false,prepare_recovery_present:true,attempts:0,work_lease_present:false,next_work_fence:1},None,ClaimRequest {holder:"member".to_owned(),now_ms:1000});
    let bad_attempts=memory_workspace_creation("wks_first",MemoryPreparation {preparing:true,resolved_commit_present:false,prepare_recovery_present:false,attempts:1,work_lease_present:false,next_work_fence:1},None,ClaimRequest {holder:"member".to_owned(),now_ms:1000});
    let bad_next_work_fence=memory_workspace_creation("wks_first",MemoryPreparation {preparing:true,resolved_commit_present:false,prepare_recovery_present:false,attempts:0,work_lease_present:false,next_work_fence:2},None,ClaimRequest {holder:"member".to_owned(),now_ms:1000});
    let resume=memory_workspace_creation("other",MemoryPreparation {preparing:true,resolved_commit_present:false,prepare_recovery_present:false,attempts:0,work_lease_present:true,next_work_fence:2},Some(live),ClaimRequest {holder:"member".to_owned(),now_ms:1000});
    let refused=memory_workspace_creation("other",MemoryPreparation {preparing:true,resolved_commit_present:false,prepare_recovery_present:false,attempts:0,work_lease_present:true,next_work_fence:2},Some(live),ClaimRequest {holder:"other".to_owned(),now_ms:1000});
    let ghost old=lease_facts(expired);
    let now=expired.observe().until_ms;
    let takeover=memory_workspace_creation("other",MemoryPreparation {preparing:true,resolved_commit_present:false,prepare_recovery_present:false,attempts:0,work_lease_present:true,next_work_fence:2},Some(expired),ClaimRequest {holder:"other".to_owned(),now_ms:now});
    let reacquired=memory_workspace_creation("other",MemoryPreparation {preparing:true,resolved_commit_present:false,prepare_recovery_present:false,attempts:0,work_lease_present:true,next_work_fence:2},Some(expired),ClaimRequest {holder:"member".to_owned(),now_ms:now});
    let refused_kind=memory_workspace_creation("other",MemoryPreparation {preparing:true,resolved_commit_present:false,prepare_recovery_present:false,attempts:0,work_lease_present:true,next_work_fence:2},Some(wrong_kind),ClaimRequest {holder:"member".to_owned(),now_ms:1000});
    let overflow_now=overflow.observe().until_ms;
    let exhausted=memory_workspace_creation("other",MemoryPreparation {preparing:true,resolved_commit_present:false,prepare_recovery_present:false,attempts:0,work_lease_present:true,next_work_fence:2},Some(overflow),ClaimRequest {holder:"member".to_owned(),now_ms:overflow_now});
    proof {reveal_strlit("workspace:");reveal_strlit("wks_first");reveal_strlit(":create");reveal_strlit("workspace:wks_first:create");reveal_strlit("member");reveal_strlit("other"); assert("workspace:"@ + "wks_first"@ + ":create"@ =~= "workspace:wks_first:create"@);}
    let ghost first_exact=match &first {
        LeasePlan::Replace(lease) => {
            let facts=lease_facts(lease);
            facts.0 == "workspace:wks_first:create"@ && facts.1 is CreateWorkspace && facts.2 == 1 && facts.3 is None
                && facts.4 == "member"@ && facts.5 == 6000 && facts.6 == 181000 && facts.7 is Executing
        },
        _ => false,
    };
    let ghost transfer_exact=match &takeover {
        LeasePlan::Replace(lease) => {
            let facts=lease_facts(lease);
            (facts.0,facts.1,facts.6,facts.7) == (old.0,old.1,old.6,old.7) && facts.2 as int == old.2 as int+1
                && facts.4 == "other"@ && facts.5 as int == old.5 as int+5000 && (facts.3 matches Some(origin) && origin == old.3.unwrap_or(old.2))
        },
        _ => false,
    };
    let ghost reacquire_exact=match &reacquired {
        LeasePlan::Replace(lease) => {
            let facts=lease_facts(lease);
            (facts.0,facts.1,facts.4,facts.6,facts.7) == (old.0,old.1,old.4,old.6,old.7)
                && facts.2 as int == old.2 as int+1 && facts.5 as int == old.5 as int+5000
                && (facts.3 matches Some(origin) && origin == old.3.unwrap_or(old.2))
        },
        _ => false,
    };
    assert(first_exact); // checks memory_workspace_creation_result with create_workspace_memory_creation_client::check_memory_workspace_creation in create_workspace_memory_creation::memory_creation_keeps_original_numbered_identity
    assert(blocked is Decline);
    assert(bad_preparing is Decline);
    assert(bad_resolved_commit_present is Decline);
    assert(bad_prepare_recovery_present is Decline);
    assert(bad_attempts is Decline);
    assert(bad_next_work_fence is Decline);
    assert(resume is Resume);
    assert(refused is Decline);
    assert(transfer_exact);
    assert(reacquire_exact);
    assert(refused_kind is Decline);
    assert(exhausted is Conflict);
}

}
