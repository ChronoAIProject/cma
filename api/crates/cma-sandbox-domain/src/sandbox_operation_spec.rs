use crate::lease::lease_facts;

verus! {

pub open spec fn sandbox_operation_owns_work(
    status: SandboxStatus, kind: MajorOpKind, result: bool,
) -> bool {
    result == (
        (status is Provisioning && (kind is ClaimPreparedSandbox || kind is ProvisionSandbox))
        || (status is Pausing && kind is PauseSandbox)
        || (status is Reviving && kind is ReviveSandbox)
        || (status is Rotating && kind is UpdateSandboxImage)
        || (status is Retiring && kind is RetireSandbox)
    )
}

pub open spec fn provider_plan_object_rule(entries: Option<usize>, result: bool) -> bool {
    result <==> entries is Some && entries->Some_0 > 0
}

pub open spec fn provider_plan_bytes_rule(bytes: &[u8], result: bool) -> bool {
    result <==> bytes@.len() <= 65536
}

pub open spec fn provider_plan_inputs_rule<Plan>(
    required: bool, plan: &Plan, expected: &str, result: Option<(&Plan, &str)>,
) -> bool {
    result == if required { Some((plan, expected)) } else { None }
}

pub open spec fn provider_plan_matches_rule(computed: &str, stored: &str, result: bool) -> bool {
    result <==> computed@ == stored@
}

pub open spec fn observed_recovery_rule<Conversation, Receipt>(
    observed: Option<u64>, reserved: Option<&SandboxRuntimeProvisionReservation>, boot: Option<&String>,
    absent: bool, conversations: &[Conversation], source: u64, high_water: u64,
    receipt: Option<&Receipt>, result: bool,
) -> bool {
    result <==> match observed {
        None => true,
        Some(generation) => reserved is None && boot is None && absent && conversations@.len() == 0
            && source < generation <= high_water && (generation < high_water ==> receipt is Some),
    }
}

pub open spec fn reserved_recovery_rule<Conversation, Receipt>(
    reservation: Option<&SandboxRuntimeProvisionReservation>, predecessor: Option<&ActiveOpLease>,
    operation: Option<&ActiveOpLease>, boot: Option<&String>, absent: bool,
    conversations: &[Conversation], source: u64, high_water: u64,
    receipt: Option<&Receipt>, result: bool,
) -> bool {
    result <==> match reservation {
        None => predecessor is None,
        Some(reservation) => {
            let before = lease_facts(predecessor->Some_0);
            let after = lease_facts(operation->Some_0);
            &&& operation is Some && after.1 is UpdateSandboxImage
            &&& predecessor is Some && before.1 is ReviveSandbox && before.7 is Executing
            &&& before.0 == reservation.operation_id@ && before.0 != after.0
            &&& !crate::lease::lease_origin_rule(predecessor->Some_0, 0)
            &&& before.2 < u64::MAX
            &&& crate::lease::lease_origin_rule(operation->Some_0, (before.2 as int + 1) as u64)
            &&& boot is None && absent && conversations@.len() == 0
            &&& source < reservation.generation <= high_water
            &&& reservation.generation < high_water ==> receipt is Some
        },
    }
}

pub open spec fn conversation_matches(
    old: &crate::unpublished_recovery_records::SandboxRecoveryConversationProof,
    new: &crate::unpublished_recovery_records::SandboxRecoveryConversationProof,
) -> bool {
    old.agent_id.0@ == new.agent_id.0@ && old.conversation_id@ == new.conversation_id@
        && old.history_sha256@ == new.history_sha256@
}

pub open spec fn identical_quiescence(
    old: &SandboxUnpublishedRecoveryQuiescence, new: &SandboxUnpublishedRecoveryQuiescence,
) -> bool {
    &&& old.operation_id@ == new.operation_id@
    &&& old.runtime_id@ == new.runtime_id@
    &&& old.runtime_generation == new.runtime_generation
    &&& old.home_identity@ == new.home_identity@
    &&& old.provider_plan_sha256@ == new.provider_plan_sha256@
    &&& old.runtime_process_absent == new.runtime_process_absent
    &&& old.completed_at@ == new.completed_at@
    &&& match (old.boot_id, new.boot_id) {
        (Some(before), Some(after)) => before@ == after@,
        (None, None) => true,
        _ => false,
    }
    &&& old.conversations@.len() == new.conversations@.len()
    &&& forall|i: int| 0 <= i < new.conversations@.len() ==> conversation_matches(
        &old.conversations[i], &new.conversations[i]
    )
}

pub open spec fn recovery_receipt_preserved_rule(
    retained: Option<&SandboxUnpublishedRecoveryQuiescence>,
    candidate: Option<&SandboxUnpublishedRecoveryQuiescence>, result: bool,
) -> bool {
    result <==> match (retained, candidate) {
        (None, None) => true,
        (Some(before), Some(after)) => identical_quiescence(before, after),
        _ => false,
    }
}

pub open spec fn recovery_agent_equal(
    left: &SandboxRotationAgentIdentity, right: &SandboxRotationAgentIdentity,
) -> bool {
    (left.agent_id.0@, left.workspace_id.0@, left.worktree_id.0@, left.conversation_id@)
        == (right.agent_id.0@, right.workspace_id.0@, right.worktree_id.0@, right.conversation_id@)
}

pub open spec fn recovery_record_fields_rule<Plan>(
    before: &RecoveryRecord<'_, Plan>, after: &RecoveryRecord<'_, Plan>, result: bool,
) -> bool {
    result <==> {
        &&& (before.operation@, before.admitted@) == (after.operation@, after.admitted@)
        &&& (before.sandbox.0@, before.owner.0@, before.profile.0@, before.revision, before.digest@)
            == (after.sandbox.0@, after.owner.0@, after.profile.0@, after.revision, after.digest@)
        &&& before.agents@.len() == after.agents@.len()
        &&& forall|i: int| 0 <= i < before.agents@.len() ==> recovery_agent_equal(&before.agents[i], &after.agents[i])
        &&& match (before.predecessor, after.predecessor) {
            (None, None) => true,
            (Some(left), Some(right)) => lease_facts(left) == lease_facts(right),
            _ => false,
        }
        &&& before.proved_sandbox.0@ == after.proved_sandbox.0@
        &&& (before.runtime@, before.generation, before.observed, before.home@)
            == (after.runtime@, after.generation, after.observed, after.home@)
        &&& match (before.reservation, after.reservation) {
            (None, None) => true,
            (Some(left), Some(right)) => left.generation == right.generation && left.operation_id@ == right.operation_id@,
            _ => false,
        }
        &&& match (before.boot, after.boot) {
            (None, None) => true,
            (Some(left), Some(right)) => left@ == right@,
            _ => false,
        }
        &&& (before.absent, before.requires_quiescence, before.plan_digest@)
            == (after.absent, after.requires_quiescence, after.plan_digest@)
        &&& before.conversations@.len() == after.conversations@.len()
        &&& forall|i: int| 0 <= i < before.conversations@.len() ==> conversation_matches(
            &before.conversations[i], &after.conversations[i])
    }
}

#[verifier::prophetic]
pub open spec fn recovery_plan_unique<'a, Plan, Equal: FnOnce(&'a Plan, &'a Plan) -> bool>(
    equal: Equal, before: &'a Plan, after: &'a Plan,
) -> bool {
    !(equal.ensures((before, after), true) && equal.ensures((before, after), false))
}

#[verifier::prophetic]
pub open spec fn recovery_record_retained_rule<'a, Plan, Equal: FnOnce(&'a Plan, &'a Plan) -> bool>(
    before: &RecoveryRecord<'a, Plan>, after: &RecoveryRecord<'a, Plan>, plan_equal: Equal, result: bool,
) -> bool {
    result <==> {
        &&& recovery_record_fields_rule(before, after, true)
        &&& plan_equal.ensures((before.plan, after.plan), true)
        &&& before.receipt is None || recovery_receipt_preserved_rule(before.receipt, after.receipt, true)
    }
}

#[verifier::prophetic]
pub open spec fn recovery_save_rule<'a, Plan, Equal: FnOnce(&'a Plan, &'a Plan) -> bool>(
    status: SandboxStatus, before: Option<&RecoveryRecord<'a, Plan>>, after: Option<&RecoveryRecord<'a, Plan>>,
    prior_failure: Option<&SandboxFailedRuntimeProvision>, next_failure: Option<&SandboxFailedRuntimeProvision>,
    attempted: bool, next_attempted: bool, plan_equal: Equal, result: Result<(), SandboxModelError>,
) -> bool {
    let preserved = match (before, after) {
        (None, None) => true,
        (Some(left), Some(right)) => recovery_record_retained_rule(left, right, plan_equal, true)
            && recovery_receipt_preserved_rule(left.receipt, right.receipt, true),
        _ => false,
    };
    if (after is None && (status is Retiring || status is Retired))
        || (preserved && attempted == next_attempted
            && crate::failed_provision_record::failed_provision_preservation_rule(prior_failure, next_failure, true)) {
        result is Ok
    } else {
        result == Err(SandboxModelError::InvalidValue { field: "sandbox.unpublished_runtime_recovery.quiescence" })
    }
}

pub open spec fn recovery_receipt_header_rule(
    receipt: &SandboxUnpublishedRecoveryQuiescence, operation: &str, runtime: &str,
    generation: u64, home: &str, boot: Option<&str>, digest: &str, result: bool,
) -> bool {
    result <==> {
        &&& receipt.operation_id@ == operation@ && receipt.runtime_id@ == runtime@
        &&& receipt.runtime_generation == generation && receipt.home_identity@ == home@
        &&& (receipt.boot_id is None && boot is None)
            || (receipt.boot_id is Some && boot is Some && receipt.boot_id->Some_0@ == boot->Some_0@)
        &&& receipt.provider_plan_sha256@ == digest@
        &&& receipt.runtime_process_absent
        &&& !cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(receipt.completed_at@), None)
    }
}

pub open spec fn recovery_pair(
    row: &SandboxRecoveryConversationProof, agent: &AgentId, conversation: &str,
) -> bool {
    row.agent_id.0@ == agent.0@ && row.conversation_id@ == conversation@
}

pub open spec fn recovery_conversation_index_rule(
    rows: Seq<SandboxRecoveryConversationProof>, agent: &AgentId, conversation: &str, result: Option<usize>,
) -> bool {
    match result {
        Some(index) => {
            &&& index < rows.len()
            &&& recovery_pair(&rows[index as int], agent, conversation)
            &&& forall|i: int| 0 <= i < index ==> !recovery_pair(&rows[i], agent, conversation)
        }
        None => forall|i: int| 0 <= i < rows.len() ==> !recovery_pair(&rows[i], agent, conversation),
    }
}

pub open spec fn recovery_first_pair(rows: Seq<SandboxRecoveryConversationProof>, index: int) -> bool {
    forall|i: int| 0 <= i < index ==> rows[i].agent_id.0@ != rows[index].agent_id.0@
        || rows[i].conversation_id@ != rows[index].conversation_id@
}

pub open spec fn recovery_unique_pairs_rule(rows: Seq<SandboxRecoveryConversationProof>, result: bool) -> bool {
    result <==> forall|i: int| 0 <= i < rows.len() ==> recovery_first_pair(rows, i)
}

pub open spec fn recovery_proof_covered(
    rows: Seq<SandboxRecoveryConversationProof>, proof: &SandboxRecoveryConversationProof,
) -> bool {
    exists|i: int| 0 <= i < rows.len() && rows[i].agent_id.0@ == proof.agent_id.0@
        && rows[i].conversation_id@ == proof.conversation_id@
}

pub open spec fn recovery_pairs_covered_rule(
    expected: Seq<SandboxRecoveryConversationProof>, actual: Seq<SandboxRecoveryConversationProof>, result: bool,
) -> bool {
    result <==> forall|i: int| 0 <= i < expected.len() ==> recovery_proof_covered(actual, &expected[i])
}

pub open spec fn recovery_history_valid(proof: &SandboxRecoveryConversationProof) -> bool {
    let bytes = vstd::utf8::encode_utf8(proof.history_sha256@);
    bytes.len() == 64 && forall|index: int| 0 <= index < bytes.len()
        ==> crate::binding::validation::binding_digest_byte(#[trigger] bytes[index])
}

pub open spec fn recovery_receipt_members_rule(
    expected: Seq<SandboxRecoveryConversationProof>, actual: Seq<SandboxRecoveryConversationProof>, result: bool,
) -> bool {
    result <==> {
        &&& recovery_unique_pairs_rule(actual, true)
        &&& recovery_pairs_covered_rule(expected, actual, true)
        &&& recovery_pairs_covered_rule(actual, expected, true)
        &&& forall|i: int| 0 <= i < actual.len() ==> recovery_history_valid(&actual[i])
    }
}

pub open spec fn recovery_binding_matches_rule(
    suspended: Option<&RuntimeBinding>, runtime_id: &str, generation: u64,
    boot: Option<&str>, result: bool,
) -> bool {
    result <==> suspended is None || {
        &&& suspended->Some_0.runtime_id@ == runtime_id@
        &&& suspended->Some_0.provision_generation == Some(generation)
        &&& boot is None || suspended->Some_0.boot_id is None
            || boot->Some_0@ == suspended->Some_0.boot_id->Some_0@
    }
}

pub open spec fn recovery_quiescence_state_rule(
    admitted: u64, receipt: Option<&SandboxUnpublishedRecoveryQuiescence>, runtime: Option<&RuntimeBinding>,
    suspended: Option<&RuntimeBinding>, reservation: Option<&SandboxRuntimeProvisionReservation>,
    high_water: u64, generation: u64, boot: Option<&str>, result: bool,
) -> bool {
    result <==> {
        ||| receipt is Some && exists|at: u64| cma_types::clock::checked::timestamp(
            vstd::utf8::encode_utf8(receipt->Some_0.completed_at@), Some(at)
        ) && admitted <= at
        ||| {
            &&& receipt is None && runtime is None && suspended is Some && reservation is None
            &&& high_water >= generation
            &&& boot is Some ==> high_water == generation
        }
    }
}

pub open spec fn recovery_update_operation_rule(
    operation: Option<&ActiveOpLease>, result: Option<&ActiveOpLease>,
) -> bool {
    if operation is Some && lease_facts(operation->Some_0).1 is UpdateSandboxImage {
        result == operation
    } else {
        result is None
    }
}

pub open spec fn recovery_identity_home_rule(
    sandbox: &SandboxId, owner: &SubjectId, profile: &SandboxProfileId, revision: u32, digest: &str,
    home: Option<&SandboxHomeRecovery>, retained_sandbox: &SandboxId, retained_owner: &SubjectId,
    retained_profile: &SandboxProfileId, retained_revision: u32, retained_digest: &str,
    result: Option<&SandboxHomeRecovery>,
) -> bool {
    if (sandbox.0@, owner.0@, profile.0@, revision, digest@)
        == (retained_sandbox.0@, retained_owner.0@, retained_profile.0@, retained_revision, retained_digest@) {
        result == home
    } else {
        result is None
    }
}

pub open spec fn recovery_source_header_rule(
    operation: &ActiveOpLease, retained_operation: &str, sandbox: &SandboxId, proved_sandbox: &SandboxId,
    home: &SandboxHomeRecovery, generation: u64, identity: &str, boot: Option<&str>,
    absent: bool, conversations: &[SandboxRecoveryConversationProof], result: bool,
) -> bool {
    result <==> {
        &&& lease_facts(operation).0 == retained_operation@
        &&& sandbox.0@ == proved_sandbox.0@
        &&& (home.source_generation, home.home_identity@) == (generation, identity@)
        &&& boot is None ==> absent && conversations@.len() == 0
    }
}

pub open spec fn recovery_agent_covered(
    rows: Seq<SandboxRecoveryConversationProof>, agent: &SandboxRotationAgentIdentity,
) -> bool {
    exists|i: int| 0 <= i < rows.len() && rows[i].agent_id.0@ == agent.agent_id.0@
        && rows[i].conversation_id@ == agent.conversation_id@
}

pub open spec fn recovery_agent_members_rule(
    rows: Seq<SandboxRecoveryConversationProof>, agents: Seq<SandboxRotationAgentIdentity>, result: bool,
) -> bool {
    result <==> {
        &&& rows.len() == agents.len()
        &&& recovery_unique_pairs_rule(rows, true)
        &&& forall|i: int| 0 <= i < agents.len() ==> recovery_agent_covered(rows, &agents[i])
    }
}

}
