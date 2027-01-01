use cma_sandbox_adapter::memory_authority_policy::*;
use vstd::prelude::*;

verus! {

#[verifier::prophetic]
/// The same inputs have one answer.
proof fn prepared_slot_verification_has_one_answer<'a, Call5: FnOnce() -> Option<PreparedSlotOpen<'a>>>(
    authority: u64, runtime_fence: u64, workspace_fence: u64, slot_fence: u64, workspace_superseded: bool, observe: Call5, one: PreparedSlotVerification, other: PreparedSlotVerification,
)
    requires
        prepared_slot_authority_rule(authority, runtime_fence, workspace_fence, slot_fence, workspace_superseded, None)
        ==> observe.requires(()) && prepared_slot_observation_unique(observe),
        prepared_slot_verification_rule(authority, runtime_fence, workspace_fence, slot_fence, workspace_superseded, observe, one),
        prepared_slot_verification_rule(authority, runtime_fence, workspace_fence, slot_fence, workspace_superseded, observe, other),
    ensures
        one == other,
{
}

#[verifier::prophetic]
/// The same inputs have one answer.
proof fn memory_credential_replacement_has_one_answer<Call2: FnOnce() -> bool>(
    previous: Option<u64>, current: Option<u64>, same_plan: Call2, one: MemoryCredentialReplacement, other: MemoryCredentialReplacement,
)
    requires
        previous is Some && current == previous ==> same_plan.requires(()) && memory_credential_equality_unique(same_plan),
        memory_credential_replacement_rule(previous, current, same_plan, one),
        memory_credential_replacement_rule(previous, current, same_plan, other),
    ensures
        one == other,
{
}

}
