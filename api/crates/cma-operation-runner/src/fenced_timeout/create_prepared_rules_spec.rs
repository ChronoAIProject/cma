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

pub open spec fn prepared_reread_result<L, E>(
    expected: PreparedParentRuntime, observed: PreparedParentRuntime, held: Result<Option<L>, E>,
    result: Result<Option<L>, PreparedRereadError<E>>,
) -> bool {
    let same_parent = expected.revision == observed.revision
        && prepared_binding_coordinates(expected.runtime) == prepared_binding_coordinates(observed.runtime)
        && prepared_binding_time(expected.runtime) == prepared_binding_time(observed.runtime);
    if same_parent {
        (result matches Ok(lineage) && held == Ok(lineage))
            || (result matches Err(PreparedRereadError::HeldRead(error)) && held == Err(error))
    } else {
        result == Err(PreparedRereadError::ChangedParent)
    }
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
        && journal_optional_text(expected.boot) == journal_optional_text(observed.boot))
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

pub open spec fn prepared_credential_settlement_result<T, M, C, D, W>(
    inspected: Result<T, super::PhaseBError<D, W>>,
    material: Result<Result<M, C>, super::PhaseBError<D, W>>,
    result: PreparedCredentialSettlement<T, M, C, super::PhaseBError<D, W>>,
) -> bool {
    &&& (inspected is Ok && material is Ok && material->Ok_0 is Ok
        ==> result == PreparedCredentialSettlement::Ready(inspected->Ok_0, material->Ok_0->Ok_0))
    &&& ((material is Err || (material is Ok && material->Ok_0 is Ok)) && inspected is Err
        ==> result == PreparedCredentialSettlement::Refused(inspected->Err_0))
    &&& (inspected is Ok && material is Err
        ==> result == PreparedCredentialSettlement::Refused(material->Err_0))
    &&& (material matches Ok(Err(error)) ==> {
        let lost = inspected is Err && inspected->Err_0 is CustodyLost;
        (lost ==> result == PreparedCredentialSettlement::Refused(inspected->Err_0))
            && (!lost ==> result == PreparedCredentialSettlement::NeedsRuling(inspected, error))
    })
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

pub open spec fn journal_optional_text(value: Option<&str>) -> Option<Seq<char>> {
    match value {
        None => None,
        Some(value) => Some(value@),
    }
}

pub open spec fn journal_allocation(
    request: PreparedJournalRequest,
) -> (Seq<char>, Seq<char>, Seq<char>, u64, u64) {
    (request.sandbox@, request.allocation@, request.operation@, request.origin_fence, request.generation)
}

pub open spec fn journal_writer(
    request: PreparedJournalRequest,
) -> (Seq<char>, u64, u64, Seq<char>) {
    (request.holder@, request.owner_epoch, request.write_fence, request.action_key@)
}

pub open spec fn prepared_journal_request_result(
    expected: PreparedJournalRequest, observed: PreparedJournalRequest, result: bool,
) -> bool {
    result <==> (
        journal_allocation(expected) == journal_allocation(observed)
        && journal_writer(expected) == journal_writer(observed)
        && journal_optional_text(expected.runtime) == journal_optional_text(observed.runtime)
        && ((expected.native_claim is None && observed.native_claim is None)
            || (expected.native_claim matches Some(left)
                && observed.native_claim matches Some(right)
                && cma_sandbox_contract::native_authority::same_native_claim_fields(left.request, right.request)
                && journal_recorded_matches(left.recorded, right.recorded)))
    )
}

pub open spec fn journal_recorded_matches(
    left: Option<&[ClaimField]>, right: Option<&[ClaimField]>,
) -> bool {
    (left is None && right is None)
        || (left matches Some(left) && right matches Some(right)
            && cma_sandbox_contract::native_authority::same_native_claim_fields(left, right))
}

pub open spec fn prepared_checkpoint_member(
    member: NativePoolMember,
) -> (Seq<char>, Seq<char>, Option<Seq<char>>) {
    let pvc = match member.pvc_uid {
        Some(uid) => Some(uid@),
        None => None,
    };
    (member.name@, member.uid@, pvc)
}

pub open spec fn prepared_checkpoint_roster(
    proved: Seq<NativePoolMember>, stored: Seq<NativePoolMember>,
) -> bool {
    &&& proved.len() == stored.len()
    &&& forall|i: int| 0 <= i < proved.len() ==>
        prepared_checkpoint_member(#[trigger] proved[i]) == prepared_checkpoint_member(stored[i])
}

pub open spec fn prepared_member_assignment_result(
    claim: (&str, &str, Option<&str>), receipt: (&str, &str, Option<&str>), result: Option<&str>,
) -> bool {
    let identity = (claim.0@, claim.1@) == (receipt.0@, receipt.1@);
    let assignment = claim.2 matches Some(expected)
        && receipt.2 matches Some(observed) && expected@ == observed@;
    if identity && assignment { result == claim.2 } else { result is None }
}

pub open spec fn prepared_cleanup_checkpoint_result(
    proved: PreparedCleanupCheckpoint, stored: Option<PreparedCleanupCheckpoint>, result: bool,
) -> bool {
    result <==> (stored matches Some(stored)
        && cma_sandbox_contract::native_authority::same_native_claim_fields(
            proved.authority.request, stored.authority.request)
        && journal_recorded_matches(proved.authority.recorded, stored.authority.recorded)
        && prepared_checkpoint_roster(proved.members@, stored.members@))
}


pub open spec fn prepared_admitted_checkpoint_member(
    members: Seq<NativePoolMember>, admitted: &NativePoolMember, index: int,
) -> bool {
    &&& 0 <= index < members.len()
    &&& members[index].name@ == admitted.name@
    &&& members[index].uid@ == admitted.uid@
}

pub open spec fn prepared_exact_checkpoint(
    proved: PreparedCleanupCheckpoint, stored: Option<PreparedCleanupCheckpoint>,
) -> bool {
    stored matches Some(stored)
        && cma_sandbox_contract::native_authority::same_native_claim_fields(
            proved.authority.request, stored.authority.request)
        && journal_recorded_matches(proved.authority.recorded, stored.authority.recorded)
        && prepared_checkpoint_roster(proved.members@, stored.members@)
}

pub open spec fn prepared_rollback_checkpoint_result(
    proved: PreparedCleanupCheckpoint, stored: Option<PreparedCleanupCheckpoint>,
    admitted: &NativePoolMember, result: bool,
) -> bool {
    let admitted_member = exists|i: int| #[trigger] prepared_admitted_checkpoint_member(
        proved.members@, admitted, i,
    );
    result <==> (prepared_exact_checkpoint(proved, stored) && admitted_member)
}

pub open spec fn prepared_inspection_ready_result(status: Option<(bool, bool)>, result: bool) -> bool {
    result <==> (status matches Some((installed, restoring)) && installed && !restoring)
}

pub open spec fn prepared_publication_wakes_result(confirmation: Confirmed<()>, result: bool) -> bool {
    result <==> (confirmation is Applied || confirmation is Replayed)
}


pub open spec fn prepared_retry_delay_result(attempt: u32, delay: u64) -> bool {
    &&& (delay == 250 <==> attempt == 0)
    &&& (delay == 500 <==> attempt == 1)
    &&& (delay == 1_000 <==> attempt == 2)
    &&& (delay == 2_000 <==> attempt >= 3)
}

pub open spec fn prepared_parent_read_result<T, E, D, W>(
    observed: Result<Option<T>, E>, delay: D, result: Result<T, PhaseBError<D, W>>,
) -> bool {
    &&& (result == Err(PhaseBError::RetryAfter(delay)) <==> observed is Err)
    &&& (result == Err(PhaseBError::CustodyLost) <==> observed == Ok(None))
    &&& (observed matches Ok(Some(parent)) ==> result == Ok(parent))
}

}
