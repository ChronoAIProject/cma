use cma_operation_runner::fenced_timeout::{create_workspace_memory_terminal::*,create_workspace_publication::WorkspacePublicationFields};
use cma_sandbox_domain::lease::{ActiveOpLease,OpExecPhase,lease_facts};
use vstd::prelude::*;

verus! {

pub fn check_memory_workspace_expiry_fence(live:&ActiveOpLease,rollback:&ActiveOpLease)
    requires lease_facts(live).7 is Executing, lease_facts(live).6 > i64::MIN, lease_facts(live).6 < i64::MAX,
        lease_facts(rollback).7 is FencingRollback,
{
    let deadline=live.observe().deadline_ms;
    let early=memory_workspace_expiry_fence(live,deadline-1);
    let equal=memory_workspace_expiry_fence(live,deadline);
    let late=memory_workspace_expiry_fence(live,deadline+1);
    let fenced=memory_workspace_expiry_fence(rollback,i64::MAX);
    assert(early is None && equal == Some(OpExecPhase::FencingRollback) && late == Some(OpExecPhase::FencingRollback) && fenced is None); // checks memory_workspace_expiry_fence_result with create_workspace_memory_terminal_client::check_memory_workspace_expiry_fence in create_workspace_memory_terminal::memory_rollback_fences_at_equality_only_once
}

pub fn check_memory_create_workspace_publication(live:&ActiveOpLease,rollback:&ActiveOpLease,remove:&ActiveOpLease)
    requires lease_facts(live).1 is CreateWorkspace, lease_facts(live).7 is Executing, lease_facts(live).6 > i64::MIN, lease_facts(live).6 < i64::MAX,
        lease_facts(rollback).1 is CreateWorkspace, lease_facts(rollback).7 is FencingRollback,
        lease_facts(remove).1 is RemoveWorkspace, lease_facts(remove).7 is Executing, lease_facts(remove).6 > i64::MIN,
{
    let fields=WorkspacePublicationFields {id:"workspace",sandbox:"sandbox",owner:"owner",name:"project",path:"path",revision:7};
    let deadline=live.observe().deadline_ms;
    let ready=memory_create_workspace_publication::<u64,u64,u64>(fields,live,deadline-1,MemoryCreateWorkspaceEffect::Ready {candidate:fields,source:11,resolved:Some(13)});
    let expired=memory_create_workspace_publication::<u64,u64,u64>(fields,live,deadline,MemoryCreateWorkspaceEffect::Ready {candidate:fields,source:11,resolved:Some(13)});
    let late=memory_create_workspace_publication::<u64,u64,u64>(fields,live,deadline+1,MemoryCreateWorkspaceEffect::Ready {candidate:fields,source:17,resolved:Some(23)});
    let changed_payload=memory_create_workspace_publication::<u64,u64,u64>(fields,live,deadline-1,MemoryCreateWorkspaceEffect::Ready {candidate:fields,source:17,resolved:Some(23)});
    let wrong_id=memory_create_workspace_publication::<u64,u64,u64>(fields,live,deadline-1,MemoryCreateWorkspaceEffect::Ready {candidate:WorkspacePublicationFields {id:"other",..fields},source:11,resolved:Some(13)});
    let wrong_sandbox=memory_create_workspace_publication::<u64,u64,u64>(fields,live,deadline-1,MemoryCreateWorkspaceEffect::Ready {candidate:WorkspacePublicationFields {sandbox:"other",..fields},source:11,resolved:Some(13)});
    let wrong_owner=memory_create_workspace_publication::<u64,u64,u64>(fields,live,deadline-1,MemoryCreateWorkspaceEffect::Ready {candidate:WorkspacePublicationFields {owner:"other",..fields},source:11,resolved:Some(13)});
    let wrong_name=memory_create_workspace_publication::<u64,u64,u64>(fields,live,deadline-1,MemoryCreateWorkspaceEffect::Ready {candidate:WorkspacePublicationFields {name:"other",..fields},source:11,resolved:Some(13)});
    let wrong_path=memory_create_workspace_publication::<u64,u64,u64>(fields,live,deadline-1,MemoryCreateWorkspaceEffect::Ready {candidate:WorkspacePublicationFields {path:"other",..fields},source:11,resolved:Some(13)});
    let wrong=memory_create_workspace_publication::<u64,u64,u64>(fields,live,deadline-1,MemoryCreateWorkspaceEffect::Ready {candidate:WorkspacePublicationFields {revision:8,..fields},source:11,resolved:Some(13)});
    let absent=memory_create_workspace_publication::<u64,u64,u64>(fields,live,deadline-1,MemoryCreateWorkspaceEffect::Ready {candidate:fields,source:11,resolved:None});
    let rolled_back_ready=memory_create_workspace_publication::<u64,u64,u64>(fields,rollback,0,MemoryCreateWorkspaceEffect::Ready {candidate:fields,source:11,resolved:Some(13)});
    let discard=memory_create_workspace_publication::<u64,u64,u64>(fields,rollback,i64::MAX,MemoryCreateWorkspaceEffect::Discard {failure:19});
    let rollback_deadline=rollback.observe().deadline_ms;
    let equal_rollback=memory_create_workspace_publication::<u64,u64,u64>(fields,rollback,rollback_deadline,MemoryCreateWorkspaceEffect::Discard {failure:29});
    let early_discard=memory_create_workspace_publication::<u64,u64,u64>(fields,live,deadline-1,MemoryCreateWorkspaceEffect::Discard {failure:31});
    let equal_discard=memory_create_workspace_publication::<u64,u64,u64>(fields,live,deadline,MemoryCreateWorkspaceEffect::Discard {failure:37});
    let late_discard=memory_create_workspace_publication::<u64,u64,u64>(fields,live,deadline+1,MemoryCreateWorkspaceEffect::Discard {failure:41});
    let other_deadline=remove.observe().deadline_ms;
    let other_ready=memory_create_workspace_publication::<u64,u64,u64>(fields,remove,other_deadline-1,MemoryCreateWorkspaceEffect::Ready {candidate:fields,source:11,resolved:Some(13)});
    let removal=memory_create_workspace_publication::<u64,u64,u64>(fields,remove,0,MemoryCreateWorkspaceEffect::Discard {failure:19});
    let ghost facts=lease_facts(rollback);
    let ghost live_facts=lease_facts(live);
    proof { reveal_strlit("workspace"); reveal_strlit("sandbox"); reveal_strlit("owner"); reveal_strlit("project"); reveal_strlit("path"); reveal_strlit("other"); }
    assert((changed_payload matches MemoryCreateWorkspacePublication::Ready {source:17,resolved:23}) && late is Conflict && wrong_id is Conflict && wrong_sandbox is Conflict && wrong_owner is Conflict && wrong_name is Conflict && wrong_path is Conflict && other_ready is Conflict);
    assert((equal_rollback matches MemoryCreateWorkspacePublication::Discard {failure:29,operation,fence} && operation@ == facts.0 && fence == facts.2));
    assert((early_discard matches MemoryCreateWorkspacePublication::Discard {failure:31,operation,fence} && operation@ == live_facts.0 && fence == live_facts.2));
    assert((equal_discard matches MemoryCreateWorkspacePublication::Discard {failure:37,operation,fence} && operation@ == live_facts.0 && fence == live_facts.2));
    assert((late_discard matches MemoryCreateWorkspacePublication::Discard {failure:41,operation,fence} && operation@ == live_facts.0 && fence == live_facts.2));
    assert((ready matches MemoryCreateWorkspacePublication::Ready {source:11,resolved:13}) && expired is Conflict && wrong is Conflict && absent is Conflict && rolled_back_ready is Conflict && (discard matches MemoryCreateWorkspacePublication::Discard {failure:19,operation,fence} && operation@ == facts.0 && fence == facts.2) && removal is Conflict); // checks memory_create_workspace_publication_result with create_workspace_memory_terminal_client::check_memory_create_workspace_publication in create_workspace_memory_terminal::memory_ready_and_discard_keep_exact_custody
}

}
