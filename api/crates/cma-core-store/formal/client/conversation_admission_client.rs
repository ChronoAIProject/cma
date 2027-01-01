use cma_core_store::conversation_admission::rules::*;
use vstd::prelude::*;

verus! {

fn check_writer_fences_hold() {
    let free = writer_fences_hold(None, None, None);
    let current = writer_fences_hold(None, Some(true), None);
    let settings = writer_fences_hold(Some(false), Some(true), Some(true));
    let execution = writer_fences_hold(Some(true), Some(false), Some(true));
    let trigger = writer_fences_hold(Some(true), Some(true), Some(false));
    assert(free && current && !settings && !execution && !trigger); // checks writer_fences_hold_rule with check_writer_fences_hold in conversation_admission::an_ended_fence_ends_the_write
}

fn check_prompt_waits() {
    let ending = prompt_waits(true, true, Some(false));
    let ready = prompt_waits(true, true, Some(true));
    let unowned = prompt_waits(true, true, None);
    let unclaimed = prompt_waits(false, true, Some(false));
    let other = prompt_waits(true, false, Some(false));
    assert(ending && !ready && !unowned && !unclaimed && !other); // checks prompt_waits_rule with check_prompt_waits in conversation_admission::a_claimed_prompt_waits_for_its_owner
}

fn check_reads_access() {
    let command = reads_access(true, true);
    let unguarded = reads_access(true, false);
    let unfenced = reads_access(false, true);
    assert(command && !unguarded && !unfenced); // checks reads_access_rule with check_reads_access in conversation_admission::the_access_is_read_for_a_guarded_command
}

fn check_admission_parent() {
    let same = admission_parent(true, Some(true));
    let other = admission_parent(true, Some(false));
    let unread = admission_parent(true, None);
    let unguarded = admission_parent(false, Some(true));
    assert(same is Access && other is Stored && unread is Stored && unguarded is Unguarded); // checks admission_parent_rule with check_admission_parent in conversation_admission::the_guard_names_the_sandbox
}

fn check_writer_proof() {
    let settings = writer_proof(true, true, true, true);
    let execution = writer_proof(false, true, true, true);
    let policy = writer_proof(false, false, true, false);
    let trigger = writer_proof(false, false, true, true);
    let unclaimed = writer_proof(false, false, false, false);
    assert(settings is Settings && execution is Execution && policy is Policy && trigger is Checked && unclaimed is Checked); // checks writer_proof_rule with check_writer_proof in conversation_admission::one_fence_proves_the_writer
}

fn check_policy_admits() {
    let personal = policy_admits(Some(true));
    let organization = policy_admits(Some(false));
    let absent = policy_admits(None);
    assert(personal && !organization && absent); // checks policy_admits_rule with check_policy_admits in conversation_admission::only_a_personal_sandbox_needs_no_fence
}

fn check_asks_payer() {
    let plain = asks_payer(false, None, false);
    let stopping = asks_payer(false, Some(true), false);
    let other = asks_payer(false, Some(false), true);
    let idle = asks_payer(false, None, true);
    let delivered = asks_payer(false, Some(true), true);
    let claimed = asks_payer(true, None, false);
    assert(plain && stopping && other && idle && !delivered && !claimed); // checks asks_payer_rule with check_asks_payer in conversation_admission::only_the_sole_delivery_of_an_interrupt_asks_no_payer
}

}
