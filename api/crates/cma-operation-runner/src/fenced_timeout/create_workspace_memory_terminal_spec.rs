verus! {

use cma_sandbox_domain::lease::lease_facts;

pub open spec fn memory_workspace_expiry_fence_result(lease:&ActiveOpLease,now:i64,phase:Option<OpExecPhase>) -> bool {
    let facts=lease_facts(lease);
    &&& (phase == Some(OpExecPhase::FencingRollback) <==> facts.7 is Executing && now >= facts.6)
    &&& (phase is Some ==> phase == Some(OpExecPhase::FencingRollback))
}

pub open spec fn memory_publication_coordinates(fields:WorkspacePublicationFields<'_>) -> (Seq<char>,Seq<char>,Seq<char>,Seq<char>,Seq<char>,u64) {
    (fields.id@,fields.owner@,fields.sandbox@,fields.name@,fields.path@,fields.revision)
}

pub open spec fn memory_create_workspace_publication_result<S,C,F>(claimed:WorkspacePublicationFields<'_>,lease:&ActiveOpLease,now:i64,effect:MemoryCreateWorkspaceEffect<'_,S,C,F>,action:MemoryCreateWorkspacePublication<'_,S,C,F>) -> bool {
    let facts=lease_facts(lease);
    let ready = facts.1 is CreateWorkspace && facts.7 is Executing && now < facts.6
        && (effect matches MemoryCreateWorkspaceEffect::Ready {candidate,resolved:Some(_),..}
            && memory_publication_coordinates(claimed) == memory_publication_coordinates(candidate));
    let discarded = facts.1 is CreateWorkspace && effect is Discard;
    &&& (action is Ready <==> ready)
    &&& (action is Discard <==> discarded)
    &&& (action is Conflict <==> !ready && !discarded)
    &&& (action matches MemoryCreateWorkspacePublication::Ready {source,resolved} ==>
        (effect matches MemoryCreateWorkspaceEffect::Ready {source:original,resolved:Some(commit),..} && original == source && commit == resolved))
    &&& (action matches MemoryCreateWorkspacePublication::Discard {failure,operation,fence} ==> effect == MemoryCreateWorkspaceEffect::Discard {failure}
        && operation@ == facts.0 && fence == facts.2)
}

}
