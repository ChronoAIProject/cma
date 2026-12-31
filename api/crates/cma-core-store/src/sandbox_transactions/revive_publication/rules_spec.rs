verus! {

/// The comparison of these two values has at most one answer.
#[verifier::prophetic]
pub open spec fn one_comparison<A, F: FnOnce(A, A) -> bool>(same: F, left: A, right: A) -> bool {
    !(same.ensures((left, right), true) && same.ensures((left, right), false))
}

/// The judgement of this image has at most one answer.
#[verifier::prophetic]
pub open spec fn one_judgement<F: FnOnce(&str) -> bool>(immutable: F, image: &str) -> bool {
    !(immutable.ensures((image,), true) && immutable.ensures((image,), false))
}

pub open spec fn parks_agents(kind: MajorOpKind) -> bool {
    kind is PauseSandbox || kind is UpdateSandboxImage
}

pub open spec fn revive_predecessor_rule(status: SandboxStatus, lease: Option<(MajorOpKind, OpExecPhase)>, predecessor: Predecessor) -> bool {
    let rolled_back = lease is Some && (lease->0).0 is ReviveSandbox && (lease->0).1 is FencingRollback;
    let known = lease is Some && (parks_agents((lease->0).0) || (lease->0).0 is ReviveSandbox);
    &&& status is Paused && rolled_back ==> predecessor is Stored
    &&& status is Paused && known && !rolled_back ==> predecessor is Current
    &&& !(status is Paused && known) ==> predecessor is Nothing
}

pub open spec fn parking_operation_rule(kind: MajorOpKind, fence: u64, revive_fence: u64, parked: bool) -> bool {
    parked <==> parks_agents(kind) && fence < revive_fence
}

#[verifier::prophetic]
pub open spec fn pinned_image_rule<F: FnOnce(&str) -> bool>(image: Option<&str>, immutable: F, pinned: Option<&str>) -> bool {
    &&& pinned is Some <==> image is Some && immutable.ensures((image->0,), true)
    &&& pinned is Some ==> pinned == image
}

pub open spec fn credential_renewal_rule(managed: bool, expires_at: Option<u64>, deadline_ms: i64, lacks_access: bool, renewal: CredentialRenewal) -> bool {
    let outlives = expires_at is Some && expires_at->0 as int > deadline_ms as int / 1000;
    &&& !managed ==> renewal is Keep
    &&& managed && deadline_ms < 0 ==> renewal is Refuse
    &&& managed && deadline_ms >= 0 && outlives && !lacks_access ==> renewal is Keep
    &&& managed && deadline_ms >= 0 && !(outlives && !lacks_access) ==> renewal is Renew
}

#[verifier::prophetic]
pub open spec fn planned_revive_rule<S, F: FnOnce(&S, &S) -> bool>(planned: &S, requested: &S, same: F, matches: bool) -> bool {
    matches <==> same.ensures((planned, requested), true)
}

pub open spec fn revive_publishes_rule(resource: &OperationResource, kind: MajorOpKind, phase: OpExecPhase, publishes: bool) -> bool {
    publishes <==> phase is Executing && kind is ReviveSandbox && resource is Sandbox
}

pub open spec fn revived_agent_rule(agent: (&str, &str), sandbox: (&str, &str), own: bool) -> bool {
    own <==> agent.0@ == sandbox.0@ && agent.1@ == sandbox.1@
}

pub open spec fn attachment_status_rule(attached: bool, status: AgentStatus, matches: bool) -> bool {
    matches <==> (attached <==> status is Ready)
}

pub open spec fn owner_stop_rule<S, L, P>(slots: Option<S>, predecessor: Option<L>, proof: Option<P>, evidence: Option<(S, L, P)>) -> bool {
    &&& evidence is Some <==> slots is Some && predecessor is Some && proof is Some
    &&& evidence is Some ==> evidence->0 == (slots->0, predecessor->0, proof->0)
}

#[verifier::prophetic]
pub open spec fn published_credential_rule<S, A, F: FnOnce(&S, &S) -> bool, G: Fn(&A, &A) -> bool>(
    stored: &StoredCredential<'_, S, A>,
    sandbox: &PublishedCredential<'_, S, A>,
    same_source: F,
    same_authority: G,
    published: bool,
) -> bool {
    published <==> {
        &&& stored.sandbox_id@ == sandbox.sandbox_id@
        &&& stored.owner@ == sandbox.owner@
        &&& same_source.ensures((stored.source, sandbox.source), true)
        &&& same_authority.ensures((stored.authority, sandbox.authority), true)
        &&& stored.source_is_valid
        &&& stored.connection_matches
        &&& sandbox.current is Some
        &&& same_authority.ensures((sandbox.current->0, sandbox.authority), true)
    }
}

pub open spec fn attached_generation_rule(generation: Option<u64>, bound: Option<u64>) -> bool {
    &&& bound is Some <==> generation is Some && generation->0 > 0
    &&& bound is Some ==> bound == generation
}

pub open spec fn conversation_generation_rule(previous: Option<u64>, runtime: u64, next: Option<u64>) -> bool {
    &&& next is Some <==> previous is Some && 0 < previous->0 < u64::MAX
    &&& next is Some ==> next->0 == if previous->0 + 1 > runtime { previous->0 + 1 } else { runtime as int }
}

pub open spec fn attachment_proof_rule(answer: AnsweredAgent<'_>, agent: ReopenedAgent<'_>, generation: u64, proved: bool) -> bool {
    proved <==> {
        &&& agent.status is Ready
        &&& answer.agent@ == agent.agent@
        &&& answer.runtime@ == agent.runtime@
        &&& agent.boot is Some && (agent.boot->0)@ == answer.boot@
        &&& answer.fence > 0
        &&& answer.operation@ != ""@
        &&& agent.conversation is Some && (agent.conversation->0)@ == answer.conversation@
        &&& agent.conversation_generation == Some(generation)
    }
}

pub open spec fn single_attachment_rule<T>(replaced: Option<T>, first: bool) -> bool {
    first <==> replaced is None
}

} // verus!
