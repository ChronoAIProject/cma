verus! {

pub open spec fn prepared_create_executes_result(kind: MajorOpKind, phase: OpExecPhase, result: bool) -> bool {
    result <==> (kind is ClaimPreparedSandbox && phase is Executing)
}

pub open spec fn prepared_lineage_result<T>(lineage: Option<T>, result: Result<T, MissingPreparedLineage>) -> bool {
    &&& (result is Ok <==> lineage is Some)
    &&& (result matches Ok(retained) ==> lineage == Some(retained))
    &&& (lineage is None ==> result == Err(MissingPreparedLineage))
}

pub open spec fn prepared_binding_coordinates(runtime: Option<PreparedBinding>) ->
    Option<(Seq<char>, Seq<char>, Option<Seq<char>>, Option<u64>)>
{
    match runtime {
        None => None,
        Some(binding) => Some((
            binding.handle@,
            binding.image@,
            match binding.boot { Some(boot) => Some(boot@), None => None },
            binding.generation,
        )),
    }
}

pub open spec fn prepared_binding_time(runtime: Option<PreparedBinding>) -> Option<Seq<char>> {
    match runtime { Some(binding) => Some(binding.bound_at@), None => None }
}

pub open spec fn prepared_parent_runtime_matches_result(
    expected: PreparedParentRuntime, observed: PreparedParentRuntime, result: bool,
) -> bool {
    result <==> (expected.revision == observed.revision
        && prepared_binding_coordinates(expected.runtime) == prepared_binding_coordinates(observed.runtime)
        && prepared_binding_time(expected.runtime) == prepared_binding_time(observed.runtime))
}

pub open spec fn prepared_resource_identity(resources: PreparedResources) ->
    (u64, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>)
{
    (resources.fence, resources.operation@, resources.agent@,
        resources.commit@, resources.worktree@, resources.home@)
}

pub open spec fn prepared_resources_match_result(
    expected: PreparedResources, observed: PreparedResources, output_stream: u128, result: bool,
) -> bool {
    result <==> (output_stream != 0
        && prepared_resource_identity(expected) == prepared_resource_identity(observed)
        && expected.conversation@ == observed.conversation@
        && expected.branch@ == observed.branch@)
}

pub open spec fn prepared_rollback_matches_result(
    target: PreparedRollbackTarget, observed: PreparedRollbackBinding, result: bool,
) -> bool {
    let target_identity = (target.sandbox@, target.allocation@, target.claim_uid@);
    let observed_identity = (observed.parent@, observed.allocation@, observed.claim_uid@);
    result <==> (target.kind is ClaimPreparedSandbox
        && target_identity == observed_identity
        && target.claim_version@ == observed.claim_version@
        && (Some(target.generation), target.generation) == (observed.runtime_generation, observed.claim_generation)
        && observed.boot is Some)
}

pub open spec fn prepared_runtime_matches_result(
    workspace: PreparedWorkspace, admitted_generation: u64,
    expected: PreparedBinding, observed: PreparedBinding, result: bool,
) -> bool {
    result <==> (workspace.commit is Some && workspace.conversation is Some
        && workspace.setup_ready && workspace.skills_present
        && expected.generation == Some(admitted_generation)
        && (expected.handle@, expected.image@, expected.generation)
            == (observed.handle@, observed.image@, observed.generation)
        && (match (expected.boot, observed.boot) {
            (None, None) => true,
            (Some(expected), Some(observed)) => expected@ == observed@,
            _ => false,
        }))
}

pub open spec fn prepared_adoption_matches_result(facts: PreparedAdoption, result: bool) -> bool {
    let scope = facts.resource is Sandbox && facts.kind is ClaimPreparedSandbox && facts.phase is Executing;
    let reserved_for_parent = facts.sandbox@ == facts.target@;
    let installed = facts.installed matches Some(actual)
        && facts.admitted_installation matches Some(expected) && actual@ == expected@;
    result <==> (scope && facts.status is Provisioning && facts.reservation_claimed
        && reserved_for_parent && facts.sandbox@ == facts.reservation@
        && installed && facts.credential_generation == Some(1))
}

pub open spec fn prepared_issuance_can_rule_result<T, D, W>(
    inspected: &Result<T, super::PhaseBError<D, W>>, result: bool,
) -> bool {
    !result <==> (*inspected matches Err(failure) && failure is CustodyLost)
}

pub open spec fn prepared_issuance_disposition_result<T, D, W>(
    inspected: Result<T, super::PhaseBError<D, W>>,
    ruling: super::PhaseBError<D, W>, result: super::PhaseBError<D, W>,
) -> bool {
    (ruling is Fatal ==> result is Fatal)
        && (!(ruling is Fatal) && inspected is Err ==> result == inspected->Err_0)
        && (inspected is Ok ==> result == ruling)
}

pub open spec fn prepared_member_at(target: (&str, &str), members: Seq<(&str, &str)>, index: int) -> bool {
    0 <= index < members.len()
        && members[index].0@ == target.0@
        && members[index].1@ == target.1@
}

pub open spec fn prepared_member_index_result(
    target: (&str, &str), members: &[(&str, &str)], result: Option<usize>,
) -> bool {
    match result {
        Some(index) => prepared_member_at(target, members@, index as int)
            && forall|i: int| 0 <= i < index ==> !prepared_member_at(target, members@, i),
        None => forall|i: int| 0 <= i < members@.len() ==> !prepared_member_at(target, members@, i),
    }
}

pub open spec fn prepared_rollback_pin_result(
    target: &QuiescenceTarget, result: Option<(&str, &ProviderObjectVersion)>,
) -> bool {
    let expected = match target {
        QuiescenceTarget::Allocation { allocation_id, claim, controller } =>
            if controller is None {
                match claim {
                    Some(claim) => Some((allocation_id@, claim.uid@, claim.resource_version@)),
                    None => None,
                }
            } else {
                None
            },
        _ => None,
    };
    let pinned = match result {
        Some((allocation, claim)) => Some((allocation@, claim.uid@, claim.resource_version@)),
        None => None,
    };
    pinned == expected
}

pub open spec fn prepared_only_child_result<T>(children: &[T], result: Option<&T>) -> bool {
    &&& (result is Some <==> children@.len() == 1)
    &&& (result matches Some(child) ==> *child == children@[0])
}

}
