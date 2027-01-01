//! Complete delivery of the exact recorded runtime canary operation.

use crate::runtime_canary_admission_rules::{
    runtime_canary_dispatch, runtime_canary_fresh, runtime_canary_redemption_open,
    RuntimeCanaryDesktop, RuntimeCanaryDispatch, RuntimeCanaryFresh, RuntimeCanaryLane,
    RuntimeCanaryRedemption,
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
use std::future::Future;

// formal: blocked — Probe only a Debian Desktop release and reuse that exact release's observed capability. | Desktop provider observation | runtime_canary_fresh | lifecycle_validation::canary_redemption_probes_only_the_original_desktop_release
pub async fn fresh_runtime_canary<'a, Release, Read>(
    release: Option<&'a Release>,
    lane: impl FnOnce(&Release) -> RuntimeCanaryLane,
    desktop: impl FnOnce(&'a Release) -> Read,
) -> Option<&'a Release>
where
    Read: Future<Output = Option<RuntimeCanaryDesktop>>,
{
    let release = release?;
    let lane = lane(release);
    match runtime_canary_fresh(lane, RuntimeCanaryDesktop::Unobserved) {
        RuntimeCanaryFresh::Admitted => Some(release),
        RuntimeCanaryFresh::Refused => None,
        RuntimeCanaryFresh::ProbeDesktop => {
            let observed = desktop(release)
                .await
                .unwrap_or(RuntimeCanaryDesktop::NoProvider);
            match runtime_canary_fresh(lane, observed) {
                RuntimeCanaryFresh::Admitted => Some(release),
                RuntimeCanaryFresh::Refused | RuntimeCanaryFresh::ProbeDesktop => None,
            }
        }
    }
}

// formal: blocked — Refuse a closed queue, observe readiness, then validate and write the original redemption. | task queue, runtime probe and lifecycle Store | runtime_canary_redemption_open | lifecycle_validation::canary_redemption_reads_then_validates_then_writes
pub async fn redeem_runtime_canary<Request, Fresh, Prepared, Reply, Error, Write>(
    tasks_closed: bool,
    request: Request,
    closed_error: impl FnOnce() -> Error,
    observe: impl AsyncFnOnce(&Request) -> Option<Fresh>,
    prepare: impl FnOnce(Request, Option<Fresh>) -> Result<Prepared, Error>,
    write: impl FnOnce(Prepared) -> Write,
) -> Result<Reply, Error>
where
    Write: Future<Output = Result<Reply, Error>>,
{
    if !runtime_canary_redemption_open(tasks_closed) {
        return Err(closed_error());
    }
    let fresh = observe(&request).await;
    let prepared = prepare(request, fresh)?;
    write(prepared).await
}

// formal: blocked — Refuse an opening request outside the enabled policy scope before the store write. | lifecycle Store | retained_policy_open | lifecycle_validation::canary_configure_preserves_closed_before_write
pub async fn configure_runtime_canary<Revision, Error, Write>(
    open: bool,
    scope_enabled: bool,
    write: impl FnOnce(bool) -> Write,
) -> Result<Option<Revision>, Error>
where
    Write: Future<Output = Result<Revision, Error>>,
{
    if !crate::retained_control_rules::retained_policy_open(open, scope_enabled) {
        return Ok(None);
    }
    write(open).await.map(Some)
}

// formal: blocked — Read fresh release eligibility before the original request is decoded and written. | configured catalog projection and lifecycle Store | runtime_canary_release | lifecycle_validation::canary_grant_reads_then_prepares_then_writes
pub async fn grant_runtime_canary<Request, Fresh, Prepared, Grant, Error, Write>(
    request: Request,
    fresh_release: impl FnOnce(&Request) -> Option<Fresh>,
    prepare: impl FnOnce(Request, Option<Fresh>) -> Result<Prepared, Error>,
    write: impl FnOnce(Prepared) -> Write,
) -> Result<Grant, Error>
where
    Write: Future<Output = Result<Grant, Error>>,
{
    let fresh = fresh_release(&request);
    let prepared = prepare(request, fresh)?;
    write(prepared).await
}
