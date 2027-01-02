use cma_operation_runner::fenced_timeout::create_home_save_rules::{
    cold_progress_postimage_allowed, create_home_save, HomeEvidenceAction, HomeEvidenceSave,
    HomeProgressResult,
};
use cma_sandbox_domain::{
    lease::OpExecPhase,
    runtime_binding::{runtime_boot_id_shape_rule, RuntimeBinding},
    status::SandboxStatus,
};
use vstd::prelude::*;

verus! {

pub fn check_cold_progress_postimage(runtime: &RuntimeBinding, generation: u64) {
    let bound = cold_progress_postimage_allowed("sandbox", OpExecPhase::Executing, 9, generation, "sandbox", SandboxStatus::Provisioning, 10, Some(runtime));
    let absent = cold_progress_postimage_allowed("sandbox", OpExecPhase::Executing, 9, generation, "sandbox", SandboxStatus::Provisioning, 10, None);
    let overflow = cold_progress_postimage_allowed("sandbox", OpExecPhase::Executing, u64::MAX, generation, "sandbox", SandboxStatus::Provisioning, 0, None);
    let foreign = cold_progress_postimage_allowed("sandbox", OpExecPhase::Executing, 9, generation, "other", SandboxStatus::Provisioning, 10, None);
    assert((bound ==> runtime.provision_generation == Some(generation)) && (runtime.provision_generation == Some(generation) ==> runtime_boot_id_shape_rule(runtime, bound)) && absent && !overflow && !foreign); // checks cold_progress_postimage_result with create_home_save_client::check_cold_progress_postimage in fenced_timeout::create_home_save::cold_progress_accepts_the_original_generation_and_revision
}

pub fn check_create_home_save(progress: Result<u8, u8>, acknowledgement: Option<u64>) {
    let observed = create_home_save(HomeEvidenceSave::Progress {
        result: HomeProgressResult::Unapplied(progress), acknowledgement,
    });
    let applied = create_home_save::<u8, u8, u64>(HomeEvidenceSave::Progress {
        result: HomeProgressResult::Applied(2), acknowledgement: Some(41),
    });
    let retained = create_home_save::<u8, u8, u64>(HomeEvidenceSave::Retention {
        progress: Err(17), result: Ok(None),
    });
    let lost = create_home_save::<u8, u8, u64>(HomeEvidenceSave::Retention {
        progress: Err(17), result: Ok(Some(3)),
    });
    let refused = create_home_save::<u8, u8, u64>(HomeEvidenceSave::Retention {
        progress: Err(17), result: Err(18),
    });
    assert((observed is Retain <==> acknowledgement is Some) && applied == HomeEvidenceAction::Finish(Ok(2)) && retained == HomeEvidenceAction::Finish(Err(17)) && lost == HomeEvidenceAction::Finish(Ok(3)) && refused == HomeEvidenceAction::Finish(Err(18))); // checks create_home_save_result with create_home_save_client::check_create_home_save in fenced_timeout::create_home_save::late_acknowledgement_keeps_or_overrides_the_original_save_result
}

}
