use cma_runtime::start_agent_open::*;
use vstd::prelude::*;

verus! {

pub fn check_open_slot_binding() {
    proof {
        reveal_strlit("op");
        reveal_strlit("old");
        reveal_strlit("workspace");
        reveal_strlit("tree");
        reveal_strlit("retained");
    }
    let request = OpenSlotIdentity {
        operation: "op", workspace: "workspace", worktree_workspace: "workspace", worktree: "tree",
    };
    let old = RetainedOpenSlot {
        identity: OpenSlotIdentity {
            operation: "old", workspace: "workspace",
            worktree_workspace: "workspace", worktree: "retained",
        },
        cleanup: true,
        refused_fence: Some(7),
    };
    let exact = RetainedOpenSlot { identity: request, cleanup: true, refused_fence: Some(7) };
    let resume = open_slot_binding(request, Some(old), 8, None, true);
    let reuse = open_slot_binding(request, Some(exact), 8, None, true);
    let replacement = open_slot_binding(request, Some(old), 8, None, false);
    let equal_fence = open_slot_binding(request, Some(old), 7, None, false);
    let read = open_slot_binding(request, None, 8, None, false);
    let create = open_slot_binding(request, None, 8, Some(None), false);
    let cleaned = open_slot_binding(request, None, 8, Some(Some(("op", "workspace"))), false);
    assert(resume is ResumeCleanup && reuse is Reuse && replacement is Replace && read is ReadCleanupEvidence && create is Create && cleaned is Refuse);
    assert(equal_fence is Refuse); // checks open_slot_binding_result with start_agent_open_client::check_open_slot_binding in start_agent_open::open_slot_binding_retains_cleanup_and_fence_precedence
}

pub fn check_open_checkout_preparation() {
    let refusal = 3u64;
    let launch = 5u64;
    let other = 8u64;
    let checkout = open_checkout_preparation(Some(&refusal), true, Some(&other),
        None::<&u64>, None::<&u64>, Some(&other), Some(&launch));
    let cleanup = open_checkout_preparation(None::<&u64>, true, Some(&other),
        None::<&u64>, None::<&u64>, Some(&other), Some(&launch));
    let publish = open_checkout_preparation(None::<&u64>, false, Some(&other),
        None::<&u64>, None::<&u64>, Some(&other), Some(&launch));
    let early = open_checkout_preparation(None::<&u64>, false, None::<&u64>,
        None::<&u64>, None::<&u64>, Some(&other), Some(&launch));
    let stage = open_checkout_preparation(None::<&u64>, false, None::<&u64>,
        None::<&u64>, Some(&other), Some(&other), Some(&launch));
    assert(checkout matches OpenCheckoutPreparation::CheckoutRefused(value) && value == &refusal);
    assert(cleanup is ResumeCleanup && publish is Publish && stage is Stage);
    assert(early matches OpenCheckoutPreparation::Early(plan) && plan == &launch); // checks open_checkout_preparation_result with start_agent_open_client::check_open_checkout_preparation in start_agent_open::open_checkout_preparation_keeps_refusal_and_fresh_home_priority
}

pub fn check_open_spawn_plan() {
    let claim = open_spawn_plan(None::<u64>);
    let fresh = open_spawn_plan(Some(19u64));
    assert(claim is ClaimWriter && (fresh matches OpenSpawnPlan::FreshHome(home) && home == 19)); // checks open_spawn_plan_result with start_agent_open_client::check_open_spawn_plan in start_agent_open::open_spawn_plan_keeps_prepared_home_material
}

pub fn check_open_confirmation() {
    let success = open_confirmation(Ok::<Result<u8, u8>, (bool, u8)>(Ok(3)));
    let refusal = open_confirmation(Ok::<Result<u8, u8>, (bool, u8)>(Err(5)));
    let clean = open_confirmation(Err::<Result<u8, u8>, (bool, u8)>((false, 7)));
    let retry = open_confirmation(Err::<Result<u8, u8>, (bool, u8)>((true, 9)));
    assert(success == OpenConfirmation::Started(3) && refusal == OpenConfirmation::Refused(5));
    assert(clean == OpenConfirmation::CleanUp(7) && retry == OpenConfirmation::Retry(9)); // checks open_confirmation_result with start_agent_open_client::check_open_confirmation in start_agent_open::only_terminal_open_failure_cleans_up_the_prepared_slot
}

pub fn check_open_checkout_failure() {
    proof { reveal_strlit("worktree_add_indeterminate"); reveal_strlit("worktree_add_failed"); }
    let retained = open_checkout_failure("worktree_add_indeterminate", false);
    let retry = open_checkout_failure("worktree_add_indeterminate", true);
    let refused = open_checkout_failure("worktree_add_failed", false);
    assert(retained && !retry && !refused); // checks open_checkout_failure_result with start_agent_open_client::check_open_checkout_failure in start_agent_open::only_terminal_indeterminate_checkout_retains_evidence
}

pub fn check_open_home_adoption() {
    let stage = 11u64;
    let verify = open_home_adoption(true, Some(&stage), Some((7, false)), Some(Some(8)));
    let no_stage = open_home_adoption(true, None::<&u64>, Some((7, false)), None);
    let no_adoption = open_home_adoption(true, Some(&stage), None, None);
    let ready = open_home_adoption(false, Some(&stage), Some((7, true)), None);
    let inspect = open_home_adoption(false, Some(&stage), Some((7, false)), None);
    let mark = open_home_adoption(false, Some(&stage), Some((7, false)), Some(Some(7)));
    let wrong_inode = open_home_adoption(false, Some(&stage), Some((7, false)), Some(Some(8)));
    let absent_inode = open_home_adoption(false, Some(&stage), Some((7, false)), Some(None));
    let populate = open_home_adoption(false, Some(&stage), None, Some(Some(7)));
    assert(verify matches OpenHomeAdoption::VerifyStage(original) && original == &stage);
    assert(no_stage is Refuse && no_adoption is Refuse && ready is Ready && inspect is InspectFinal);
    assert(mark is MarkPopulated && absent_inode is Populate && populate is Populate);
    assert(wrong_inode is Populate); // checks open_home_adoption_result with start_agent_open_client::check_open_home_adoption in start_agent_open::open_home_adoption_checks_exact_inode_and_overlap_first
}

}
