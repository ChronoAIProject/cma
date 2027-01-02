verus! {

pub open spec fn open_slot_binding_result(
    requested: OpenSlotIdentity<'_>, previous: Option<RetainedOpenSlot<'_>>, accepted: u64,
    cleanup_evidence: Option<Option<(&str, &str)>>, can_resume: bool, action: OpenSlotBinding,
) -> bool {
    let exact_cleanup = cleanup_evidence matches Some(Some((operation, workspace)))
        && (operation@, workspace@) == (requested.operation@, requested.workspace@);
    let old = previous->Some_0;
    let same_tree = (old.identity.worktree_workspace@, old.identity.worktree@)
        == (requested.worktree_workspace@, requested.worktree@);
    let same_workspace = old.identity.workspace@ == requested.workspace@;
    let same_operation = old.identity.operation@ == requested.operation@;
    let resume = previous is Some && can_resume && old.cleanup && same_workspace
        && !(same_operation && same_tree);
    let reuse = previous is Some && !resume && same_workspace && same_tree && same_operation;
    let replace = previous is Some && !resume && same_workspace && !same_tree
        && old.identity.worktree_workspace@ == requested.worktree_workspace@
        && (old.refused_fence matches Some(refused) && refused < accepted);
    &&& (action is ReadCleanupEvidence <==> previous is None && cleanup_evidence is None)
    &&& (action is ResumeCleanup <==> resume)
    &&& (action is Reuse <==> reuse)
    &&& (action is Replace <==> replace)
    &&& (action is Create <==> previous is None && cleanup_evidence is Some && !exact_cleanup)
    &&& (action is Refuse <==> (previous is None && exact_cleanup)
        || (previous is Some && !resume && !reuse && !replace))
}

pub open spec fn open_checkout_preparation_result<Refusal, Registration, Home, Writer, StageCandidate, Launch>(
    refusal: Option<&Refusal>, cleanup: bool, registered: Option<&Registration>, home: Option<&Home>,
    writer: Option<&Writer>, fresh: Option<&StageCandidate>, launch: Option<&Launch>,
    action: OpenCheckoutPreparation<'_, Refusal, Launch>,
) -> bool {
    let admitted = refusal is None && !cleanup;
    let early = admitted && registered is None && home is None
        && writer is None && fresh is Some && launch is Some;
    &&& (action is CheckoutRefused <==> refusal is Some)
    &&& (action matches OpenCheckoutPreparation::CheckoutRefused(value) ==> Some(value) == refusal)
    &&& (action is ResumeCleanup <==> refusal is None && cleanup)
    &&& (action is Publish <==> admitted && registered is Some)
    &&& (action is Early <==> early)
    &&& (action matches OpenCheckoutPreparation::Early(plan) ==> Some(plan) == launch)
    &&& (action is Stage <==> admitted && registered is None && !early)
}

pub open spec fn open_spawn_plan_result<Home>(pending: Option<Home>, action: OpenSpawnPlan<Home>) -> bool {
    &&& (action is ClaimWriter <==> pending is None)
    &&& (action is FreshHome <==> pending is Some)
    &&& (action matches OpenSpawnPlan::FreshHome(home) ==> Some(home) == pending)
}

pub open spec fn open_confirmation_result<Started, Refusal, Error>(
    observed: Result<Result<Started, Refusal>, (bool, Error)>,
    action: OpenConfirmation<Started, Refusal, Error>,
) -> bool {
    match action {
        OpenConfirmation::Started(started) => observed == Ok(Ok(started)),
        OpenConfirmation::Refused(refusal) => observed == Ok(Err(refusal)),
        OpenConfirmation::CleanUp(error) => observed matches Err((retryable, original))
            && !retryable && error == original,
        OpenConfirmation::Retry(error) => observed matches Err((retryable, original))
            && retryable && error == original,
    }
}

pub open spec fn open_checkout_failure_result(code: &str, retryable: bool, retain: bool) -> bool {
    retain <==> code@ == "worktree_add_indeterminate"@ && !retryable
}

pub open spec fn open_home_adoption_result<Stage>(
    overlapped: bool, stage: Option<&Stage>, adoption: Option<(u64, bool)>,
    final_inode: Option<Option<u64>>, action: OpenHomeAdoption<'_, Stage>,
) -> bool {
    let populated = adoption matches Some((_, populated)) && populated;
    let needs_read = adoption matches Some((_, populated)) && !populated;
    let exact = final_inode matches Some(Some(inode)) && inode == adoption->Some_0.0;
    &&& (action is VerifyStage <==> overlapped && stage is Some && adoption is Some)
    &&& (action matches OpenHomeAdoption::VerifyStage(verified) ==> stage == Some(verified))
    &&& (action is Refuse <==> overlapped && (stage is None || adoption is None))
    &&& (action is Ready <==> !overlapped && populated)
    &&& (action is InspectFinal <==> !overlapped && needs_read && final_inode is None)
    &&& (action is MarkPopulated <==> !overlapped && needs_read && exact)
    &&& (action is Populate <==> !overlapped && (adoption is None || (needs_read && final_inode is Some && !exact)))
}

}
