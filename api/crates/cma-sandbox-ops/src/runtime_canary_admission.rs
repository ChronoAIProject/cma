//! Complete delivery of the exact recorded runtime canary operation.

use crate::runtime_canary_admission_rules::{
    runtime_canary_dispatch, RuntimeCanaryDispatch, RuntimeCanaryRedemption,
};

// formal: blocked — Resume a retained operation before scheduling it, with refusal stopping delivery. | lifecycle Store and worker scheduler | runtime_canary_dispatch | lifecycle_validation::canary_replay_resumes_exact_operation_before_scheduling
pub async fn dispatch_runtime_canary<Error>(
    redemption: RuntimeCanaryRedemption<'_>,
    created: impl FnOnce(),
    resume: impl AsyncFnOnce(&str) -> Result<(), Error>,
    schedule: impl FnOnce(&str),
) -> Result<String, Error> {
    let id = match runtime_canary_dispatch(redemption) {
        RuntimeCanaryDispatch::Schedule(id) => {
            created();
            id
        }
        RuntimeCanaryDispatch::ResumeThenSchedule(id) => {
            resume(id).await?;
            id
        }
    };
    schedule(id);
    Ok(id.to_owned())
}
