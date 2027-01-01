use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::sandbox_operation::{
    observed_recovery_valid,
    operation_owns_work, provider_plan_bytes, provider_plan_inputs, provider_plan_matches,
    provider_plan_object,
    recovery_receipt_preserved, recovery_record_fields, recovery_record_retained, recovery_save,
    recovery_agent_members, recovery_binding_matches, recovery_conversation_index,
    recovery_identity_home, recovery_pairs_covered, recovery_quiescence_state, recovery_receipt_header,
    recovery_source_header, recovery_update_operation,
    recovery_receipt_members, recovery_unique_pairs, reserved_recovery_valid, RecoveryRecord,
};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_sandbox_operation(status: SandboxStatus, kind: MajorOpKind) {
    let holds = operation_owns_work(status, kind);
    let settled = operation_owns_work(SandboxStatus::Active, MajorOpKind::UpdateSandboxImage);
    assert(!settled); // checks sandbox_operation_owns_work with sandbox_operation_client::check_sandbox_operation in sandbox_operation::only_current_lifecycle_keeps_the_matching_operation
    assert(holds ==> !(status is Active || status is Paused || status is Failed || status is Retired));
    let provision = operation_owns_work(SandboxStatus::Provisioning, MajorOpKind::ClaimPreparedSandbox);
    let revive = operation_owns_work(SandboxStatus::Reviving, MajorOpKind::ReviveSandbox);
    let wrong = operation_owns_work(SandboxStatus::Reviving, MajorOpKind::UpdateSandboxImage);
    assert(provision && revive && !wrong);
}

pub fn check_provider_plan_object() {
    let nonempty = provider_plan_object(Some(1));
    let empty = provider_plan_object(Some(0));
    assert(nonempty && !empty); // checks provider_plan_object_rule with sandbox_operation_client::check_provider_plan_object in sandbox_operation::provider_plan_requires_object_size_and_native_quiescence
}

pub fn check_provider_plan_bytes(bytes: &[u8])
    requires bytes@.len() == 65536,
{
    let exact = provider_plan_bytes(bytes);
    assert(exact); // checks provider_plan_bytes_rule with sandbox_operation_client::check_provider_plan_bytes in sandbox_operation::provider_plan_requires_object_size_and_native_quiescence
}

pub fn check_provider_plan_inputs(plan: &u64, expected: &str) {
    let requested = provider_plan_inputs(true, plan, expected);
    let skipped = provider_plan_inputs(false, plan, expected);
    assert(requested == Some((plan, expected)) && skipped is None); // checks provider_plan_inputs_rule with sandbox_operation_client::check_provider_plan_inputs in sandbox_operation::provider_plan_requires_object_size_and_native_quiescence
}

pub fn check_provider_plan_matches(computed: &str, stored: &str)
    requires computed@ != stored@,
{
    let different = provider_plan_matches(computed, stored);
    assert(!different); // checks provider_plan_matches_rule with sandbox_operation_client::check_provider_plan_matches in sandbox_operation::provider_plan_requires_object_size_and_native_quiescence
}

pub fn check_observed_recovery() {
    let retained = observed_recovery_valid::<u8, u8>(Some(4), None, None, true, &[], 3, 4, None);
    let future = observed_recovery_valid::<u8, u8>(Some(5), None, None, true, &[], 3, 4, None);
    assert(retained && !future); // checks observed_recovery_rule with sandbox_operation_client::check_observed_recovery in sandbox_operation::recovery_requires_the_exact_allocation_and_original_fence
}

pub fn check_reserved_recovery(
    old: &ActiveOpLease, current: &ActiveOpLease,
    provision: &cma_sandbox_domain::runtime_reservation::SandboxRuntimeProvisionReservation,
)
    requires
        lease_facts(old).1 is ReviveSandbox, lease_facts(old).7 is Executing,
        lease_facts(old).0 == provision.operation_id@, lease_facts(old).0 != lease_facts(current).0,
        lease_facts(old).2 == 5, lease_facts(old).3 is None,
        lease_facts(current).1 is UpdateSandboxImage, lease_facts(current).2 == 6,
        lease_facts(current).3 is None, provision.generation == 4,
{
    let exact = reserved_recovery_valid::<u8, u8>(Some(provision), Some(old), Some(current), None, true, &[], 3, 4, None);
    assert(exact); // checks reserved_recovery_rule with sandbox_operation_client::check_reserved_recovery in sandbox_operation::recovery_requires_the_exact_allocation_and_original_fence
}

pub fn check_recovery_receipt_preserved(
    receipt: &cma_sandbox_domain::unpublished_recovery_records::SandboxUnpublishedRecoveryQuiescence,
) {
    let retained = recovery_receipt_preserved(Some(receipt), Some(receipt));
    let removed = recovery_receipt_preserved(Some(receipt), None);
    assert(retained && !removed); // checks recovery_receipt_preserved_rule with sandbox_operation_client::check_recovery_receipt_preserved in sandbox_operation::generic_recovery_saves_preserve_original_authority
}

pub fn check_recovery_record_fields(
    record: &RecoveryRecord<'_, u64>,
)
    requires record.agents@.len() == 0, record.conversations@.len() == 0,
{
    let unchanged = recovery_record_fields(record, record);
    assert(unchanged); // checks recovery_record_fields_rule with sandbox_operation_client::check_recovery_record_fields in sandbox_operation::generic_recovery_saves_preserve_original_authority
}

pub fn check_recovery_record_retained<'a>(
    record: &RecoveryRecord<'a, u64>,
)
    requires record.agents@.len() == 0, record.conversations@.len() == 0, record.receipt is None,
{
    let compare = |left: &'a u64, right: &'a u64| -> (equal: bool)
        ensures equal == (*left == *right)
    { *left == *right };
    let retained = recovery_record_retained(record, record, compare);
    assert(retained); // checks recovery_record_retained_rule with sandbox_operation_client::check_recovery_record_retained in sandbox_operation::generic_recovery_saves_preserve_original_authority
}

pub fn check_recovery_save() {
    let equal = |left: &u64, right: &u64| -> (answer: bool)
        ensures answer == (*left == *right)
    { *left == *right };
    let erased = recovery_save::<u64>(SandboxStatus::Active, None, None, None, None, true, false, equal);
    let retired = recovery_save::<u64>(SandboxStatus::Retired, None, None, None, None, true, false, equal);
    assert(erased is Err && retired is Ok); // checks recovery_save_rule with sandbox_operation_client::check_recovery_save in sandbox_operation::generic_recovery_saves_preserve_original_authority
}

pub fn check_recovery_receipt_header(
    receipt: &cma_sandbox_domain::unpublished_recovery_records::SandboxUnpublishedRecoveryQuiescence,
)
    requires receipt.boot_id is None, receipt.runtime_process_absent,
        !cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(receipt.completed_at@), None),
{
    let exact = recovery_receipt_header(
        receipt, receipt.operation_id.as_str(), receipt.runtime_id.as_str(), receipt.runtime_generation,
        receipt.home_identity.as_str(), None, receipt.provider_plan_sha256.as_str(),
    );
    assert(exact); // checks recovery_receipt_header_rule with sandbox_operation_client::check_recovery_receipt_header in sandbox_operation::receipt_requires_the_original_runtime_and_valid_completion
}

pub fn check_recovery_conversation_index(
    rows: &[cma_sandbox_domain::unpublished_recovery_records::SandboxRecoveryConversationProof],
)
    requires rows@.len() == 1,
{
    let index = recovery_conversation_index(rows, &rows[0].agent_id, rows[0].conversation_id.as_str());
    assert(index == Some(0usize)); // checks recovery_conversation_index_rule with sandbox_operation_client::check_recovery_conversation_index in sandbox_operation::recovery_conversations_are_exact_and_order_independent
}

pub fn check_recovery_unique_pairs(
    rows: &[cma_sandbox_domain::unpublished_recovery_records::SandboxRecoveryConversationProof],
)
    requires rows@.len() == 2, rows@[0].agent_id.0@ == rows@[1].agent_id.0@,
        rows@[0].conversation_id@ == rows@[1].conversation_id@,
{
    let distinct = recovery_unique_pairs(rows);
    assert(!distinct) by { // checks recovery_unique_pairs_rule with sandbox_operation_client::check_recovery_unique_pairs in sandbox_operation::recovery_conversations_are_exact_and_order_independent
        assert(!cma_sandbox_domain::sandbox_operation::recovery_first_pair(rows@, 1));
    };
}

pub fn check_recovery_pairs_covered(
    rows: &[cma_sandbox_domain::unpublished_recovery_records::SandboxRecoveryConversationProof],
)
    requires rows@.len() == 1,
{
    let missing = recovery_pairs_covered(rows, &[]);
    assert(!missing) by { // checks recovery_pairs_covered_rule with sandbox_operation_client::check_recovery_pairs_covered in sandbox_operation::recovery_conversations_are_exact_and_order_independent
        assert(!cma_sandbox_domain::sandbox_operation::recovery_proof_covered(Seq::empty(), &rows@[0]));
    };
}

pub fn check_recovery_receipt_members(
    actual: &[cma_sandbox_domain::unpublished_recovery_records::SandboxRecoveryConversationProof],
)
    requires actual@.len() == 1,
        !cma_sandbox_domain::sandbox_operation::recovery_history_valid(&actual@[0]),
{
    let invalid_digest = recovery_receipt_members(actual, actual);
    assert(!invalid_digest); // checks recovery_receipt_members_rule with sandbox_operation_client::check_recovery_receipt_members in sandbox_operation::recovery_conversations_are_exact_and_order_independent
}

pub fn check_recovery_binding(
    binding: &RuntimeBinding, boot: &str,
)
    requires binding.provision_generation == Some(3), binding.boot_id is Some, binding.boot_id->Some_0@ != boot@,
{
    let mismatch = recovery_binding_matches(Some(binding), binding.runtime_id.as_str(), 3, Some(boot));
    let unknown = recovery_binding_matches(Some(binding), binding.runtime_id.as_str(), 3, None);
    assert(!mismatch && unknown); // checks recovery_binding_matches_rule with sandbox_operation_client::check_recovery_binding in sandbox_operation::receipt_requires_the_original_runtime_and_valid_completion
}

pub fn check_recovery_quiescence_state(binding: &RuntimeBinding) {
    let earlier = recovery_quiescence_state(1, None, None, Some(binding), None, 4, 3, None);
    let newer = recovery_quiescence_state(1, None, None, Some(binding), None, 2, 3, None);
    assert(earlier && !newer); // checks recovery_quiescence_state_rule with sandbox_operation_client::check_recovery_quiescence_state in sandbox_operation::receipt_requires_the_original_runtime_and_valid_completion
}

pub fn check_recovery_update_operation(operation: &ActiveOpLease)
    requires lease_facts(operation).1 is UpdateSandboxImage,
{
    let selected = recovery_update_operation(Some(operation));
    assert(selected == Some(operation)); // checks recovery_update_operation_rule with sandbox_operation_client::check_recovery_update_operation in sandbox_operation::recovery_requires_the_exact_profile_and_home
}

pub fn check_recovery_identity_home(
    sandbox: &cma_types::SandboxId, owner: &cma_types::SubjectId, profile: &cma_types::SandboxProfileId,
    home: &cma_sandbox_domain::home_recovery_records::SandboxHomeRecovery, digest: &str,
) {
    let exact = recovery_identity_home(
        sandbox, owner, profile, 1, digest, Some(home), sandbox, owner, profile, 1, digest,
    );
    let stale = recovery_identity_home(
        sandbox, owner, profile, 1, digest, Some(home), sandbox, owner, profile, 2, digest,
    );
    assert(exact == Some(home) && stale is None); // checks recovery_identity_home_rule with sandbox_operation_client::check_recovery_identity_home in sandbox_operation::recovery_requires_the_exact_profile_and_home
}

pub fn check_recovery_source_header(
    operation: &ActiveOpLease, sandbox: &cma_types::SandboxId,
    home: &cma_sandbox_domain::home_recovery_records::SandboxHomeRecovery,
) {
    let id = operation.observe().id;
    let admitted = recovery_source_header(
        operation, id, sandbox, sandbox, home, home.source_generation, home.home_identity.as_str(), None, true, &[],
    );
    let active = recovery_source_header(
        operation, id, sandbox, sandbox, home, home.source_generation, home.home_identity.as_str(), None, false, &[],
    );
    assert(admitted && !active); // checks recovery_source_header_rule with sandbox_operation_client::check_recovery_source_header in sandbox_operation::recovery_requires_the_exact_profile_and_home
}

pub fn check_recovery_agent_members(
    rows: &[cma_sandbox_domain::unpublished_recovery_records::SandboxRecoveryConversationProof],
    agents: &[cma_sandbox_domain::rotation_records::SandboxRotationAgentIdentity],
)
    requires rows@.len() == 1, agents@.len() == 1,
        rows@[0].agent_id.0@ != agents@[0].agent_id.0@,
        rows@[0].conversation_id@ == agents@[0].conversation_id@,
{
    let shares_conversation = recovery_agent_members(rows, agents);
    assert(!shares_conversation); // checks recovery_agent_members_rule with sandbox_operation_client::check_recovery_agent_members in sandbox_operation::recovery_conversations_are_exact_and_order_independent
}

}
