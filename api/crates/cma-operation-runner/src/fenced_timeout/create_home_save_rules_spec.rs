verus! {

pub open spec fn cold_progress_postimage_result(
    sandbox: &str, phase: OpExecPhase, revision: u64, generation: u64,
    next: &str, status: SandboxStatus, next_revision: u64,
    runtime: Option<&RuntimeBinding>, allowed: bool,
) -> bool {
    let successor = phase is Executing && status is Provisioning && sandbox@ == next@
        && next_revision as int == revision as int + 1;
    match runtime {
        None => allowed <==> successor,
        Some(binding) => {
            let eligible = successor && binding.provision_generation == Some(generation);
            &&& (allowed ==> eligible)
            &&& (eligible ==> cma_sandbox_domain::runtime_binding::runtime_boot_id_shape_rule(binding, allowed))
        },
    }
}

pub open spec fn create_home_save_result<T, E, A>(
    observed: HomeEvidenceSave<T, E, A>, action: HomeEvidenceAction<T, E, A>,
) -> bool {
    match observed {
        HomeEvidenceSave::Progress { result, acknowledgement } => match result {
            HomeProgressResult::Applied(applied) => action == HomeEvidenceAction::Finish(Ok(applied)),
            HomeProgressResult::Unapplied(progress) => {
                &&& (action is Retain <==> acknowledgement is Some)
                &&& (action matches HomeEvidenceAction::Retain { progress: original, acknowledgement: retained }
                    ==> original == progress && acknowledgement == Some(retained))
                &&& (acknowledgement is None ==> action == HomeEvidenceAction::Finish(progress))
            },
        },
        HomeEvidenceSave::Retention { progress, result } => {
            &&& (result is Err ==> action matches HomeEvidenceAction::Finish(Err(_)))
            &&& (result matches Err(refusal) ==> action == HomeEvidenceAction::Finish(Err(refusal)))
            &&& (result matches Ok(Some(superseded)) ==> action == HomeEvidenceAction::Finish(Ok(superseded)))
            &&& (result == Ok(None) ==> action == HomeEvidenceAction::Finish(progress))
        },
    }
}

}
