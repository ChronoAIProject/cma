use vstd::string::StringSliceAdditionalSpecFns;
verus! {

pub open spec fn equal_texts(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left@ == right@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn one_runtime(member: Option<MemberRuntime<'_>>, sandbox: Option<MemberRuntime<'_>>) -> bool {
    match (member, sandbox) {
        (Some(member), Some(sandbox)) => {
            &&& member.id@ == sandbox.id@
            &&& member.generation == sandbox.generation
            &&& member.version@ == sandbox.version@
            &&& equal_texts(member.boot, sandbox.boot)
        },
        _ => false,
    }
}

/// Both Homes have the same volume, storage and native claim. None of them may be missing.
pub open spec fn one_home(original: Option<MemberHome<'_>>, retained: Option<MemberHome<'_>>) -> bool {
    &&& original is Some && retained is Some
    &&& original->0.volume@ == retained->0.volume@
    &&& original->0.storage is Some && retained->0.storage is Some
    &&& original->0.storage->0.reference@ == retained->0.storage->0.reference@
    &&& original->0.storage->0.generation@ == retained->0.storage->0.generation@
    &&& original->0.claim is Some && retained->0.claim is Some
    &&& original->0.claim->0@ == retained->0.claim->0@
}

pub open spec fn same_optional_text_rule(left: Option<&str>, right: Option<&str>, same: bool) -> bool {
    same <==> equal_texts(left, right)
}

pub open spec fn same_member_runtime_rule(
    member: Option<MemberRuntime<'_>>, sandbox: Option<MemberRuntime<'_>>, same: bool,
) -> bool {
    same <==> one_runtime(member, sandbox)
}

pub open spec fn member_belongs_rule(
    owned: &MemberOwner<'_>, member: Option<MemberRuntime<'_>>, sandbox: &AskingSandbox<'_>,
    same_profile: bool, same_home: bool, belongs: bool,
) -> bool {
    belongs <==> {
        &&& sandbox.operation matches Some(operation) && operation@ == owned.operation@
        &&& sandbox.owner@ == owned.owner@
        &&& same_profile
        &&& one_runtime(member, sandbox.runtime)
        &&& same_home
    }
}

pub open spec fn machine_origin_rule(
    member: &PreparedMachine<'_>, sandbox: &RetainedMachine<'_>, same_profile: bool,
    same_claim_request: bool, proved: bool,
) -> bool {
    proved <==> {
        &&& member.id@ == sandbox.id@
        &&& member.state is Claimed
        &&& member.machine
        &&& member.owner matches Some(owned) && owned.owner@ == sandbox.owner@ && owned.operation@ == sandbox.operation@
        &&& same_profile
        &&& one_home(member.home, sandbox.home)
        &&& same_claim_request
    }
}

pub open spec fn claim_cleanup_rule(kind: MajorOpKind, phase: OpExecPhase, cleanup: ClaimCleanup) -> bool {
    &&& cleanup is Running <==> phase is Executing
    &&& cleanup is Prepared <==> phase is FencingRollback && kind is ClaimPreparedSandbox
    &&& cleanup is Detached <==> phase is FencingRollback && kind is ProvisionSandbox
}

pub open spec fn reserved_agent_rule(
    agent: &MemberAgent<'_>, member: &MemberAgent<'_>, same_profile: bool, reserved: bool,
) -> bool {
    reserved <==> {
        &&& agent.sandbox@ == member.sandbox@
        &&& agent.owner@ == member.owner@
        &&& agent.workspace@ == member.workspace@
        &&& agent.worktree@ == member.worktree@
        &&& same_profile
    }
}

pub open spec fn prepared_install_rule(
    status: SandboxStatus, operation: Option<(MajorOpKind, OpExecPhase)>, lifecycle: bool,
    credential: &FirstCredential, claim_held: bool, reusable: bool,
) -> bool {
    reusable <==> {
        &&& status is Provisioning
        &&& operation matches Some(held) && held.0 is ClaimPreparedSandbox && held.1 is Executing
        &&& lifecycle
        &&& credential.managed && credential.key_generation == 0 && !credential.delivered
        &&& !credential.current && !credential.pending && !credential.revoke_debt
        &&& !credential.service_grants && !credential.service_scope
        &&& claim_held
    }
}

/// The operation is the prepared Create of this Sandbox: its ID is the Create namespace and the whole Sandbox ID.
pub open spec fn runs_own_prepared_create(sandbox: &AdoptingSandbox<'_>) -> bool {
    &&& sandbox.operation matches Some(held) && held.0 is ClaimPreparedSandbox && held.1 is Executing
    &&& sandbox.operation matches Some(held) && held.2.spec_bytes()
        == cma_sandbox_domain::workspace_bootstrap::create_prefix() + sandbox.id.spec_bytes()
}

pub open spec fn prepared_workspace_rule(
    belongs: bool, stored: &MemberWorkspace<'_>, reserved: &MemberWorkspace<'_>,
    workspace: &WaitingWorkspace<'_>, commit: &str, sandbox: &AdoptingSandbox<'_>, counts: bool,
) -> bool {
    counts <==> {
        &&& belongs
        &&& stored.id@ == reserved.id@ && stored.owner@ == reserved.owner@ && stored.sandbox@ == reserved.sandbox@
        &&& stored.name@ == reserved.name@ && stored.path@ == reserved.path@
        &&& workspace.profile_index == Some(0u16) && workspace.same_profile && workspace.empty_source && workspace.same_execution
        &&& workspace.status is Preparing && workspace.leased
        &&& workspace.commit matches Some(kept) ==> kept@ == commit@
        &&& sandbox.status is Provisioning || sandbox.status is Active
        &&& runs_own_prepared_create(sandbox)
        &&& sandbox.credential_delivered && !sandbox.capture
    }
}

pub open spec fn first_workspace_rule(profile_index: Option<u16>, candidate: &str, sandbox: &str, asks: bool) -> bool {
    asks <==> profile_index == Some(0u16) && candidate@ == sandbox@
}

pub open spec fn reserved_workspace_rule(same_profile: bool, candidate: &str, owner: &str, reserved: bool) -> bool {
    reserved <==> same_profile && candidate@ == owner@
}

pub open spec fn means_reserved_agent(owned: &MemberOwner<'_>, reserved: &str, request: &AgentRequest<'_>) -> bool {
    &&& request.operation matches Some(operation) && operation@ == owned.operation@
    &&& request.owner@ == owned.owner@
    &&& !request.bound && request.same_content && request.same_workspace_profile
    &&& request.workspace@ == reserved@
}

pub open spec fn agent_adoption_rule(
    owned: &MemberOwner<'_>, reserved: &str, request: &AgentRequest<'_>, sandbox: SandboxStatus,
    workspace: WorkspaceStatus, commits: (Option<&str>, Option<&str>), adoption: AgentAdoption,
) -> bool {
    let meant = means_reserved_agent(owned, reserved, request);
    let ready = workspace is Ready && equal_texts(commits.0, commits.1);
    &&& adoption is NotReserved <==> !meant
    &&& adoption is SandboxNotReady <==> meant && !(sandbox is Active)
    &&& adoption is WorkspaceNotReady <==> meant && sandbox is Active && !ready
}

pub open spec fn install_plan_rule(same_execution: bool, same_reaches: bool, planned: bool) -> bool {
    planned <==> same_execution && same_reaches
}

pub open spec fn create_receipt_rule(
    prepared: bool, kind: MajorOpKind, fences: (u64, u64), operations: (&str, &str), belongs: bool,
) -> bool {
    belongs <==> {
        &&& if prepared { kind is ClaimPreparedSandbox } else { kind is ProvisionSandbox }
        &&& fences.0 == fences.1
        &&& operations.0@ == operations.1@
    }
}

}
