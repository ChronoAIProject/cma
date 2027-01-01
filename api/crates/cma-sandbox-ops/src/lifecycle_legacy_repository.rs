//! Resolve and record a legacy task's source commit before allocation.

use super::lifecycle_managed_repository_rules::{
    lifecycle_legacy_repository, lifecycle_legacy_repository_response, lifecycle_normalized_commit,
    LifecycleAuthoringRefusal, LifecycleAuthoringResolution, LifecycleLegacyRepository,
};
use std::{future::Future, time::Duration};

const LEGACY_REPOSITORY_TIMEOUT: Duration = Duration::from_secs(8);

// formal: blocked — Read connection readiness, resolve and persist the exact legacy commit before returning its update. | lifecycle Store, provider and Tokio deadline | lifecycle_legacy_repository, lifecycle_legacy_repository_response, lifecycle_normalized_commit | lifecycle_validation::legacy_repository_reads_then_resolves_then_pins
pub async fn legacy_repository_preflight<Error, Raw, ResolveError, Ready, Resolve>(
    marked: bool,
    has_task: bool,
    retained: Option<&str>,
    ready: impl FnOnce() -> Ready,
    resolve: Option<impl FnOnce() -> Resolve>,
    observe: impl for<'a> FnOnce(Result<&'a Raw, &'a ResolveError>) -> LifecycleAuthoringResolution<'a>,
    persist: impl AsyncFnOnce(&[u8]) -> Result<(), Error>,
    refusal: impl FnOnce(LifecycleAuthoringRefusal) -> Error,
) -> Result<Option<Vec<u8>>, Error>
where
    Ready: Future<Output = Result<(), Error>>,
    Resolve: Future<Output = Result<Raw, ResolveError>>,
{
    match lifecycle_legacy_repository(has_task, retained, marked, resolve.is_some()) {
        LifecycleLegacyRepository::Skip => Ok(None),
        LifecycleLegacyRepository::ExistingCommit(commit) => {
            lifecycle_normalized_commit(commit.as_bytes())
                .map(Some)
                .ok_or_else(|| refusal(LifecycleAuthoringRefusal::VerificationUnavailable))
        }
        LifecycleLegacyRepository::Resolve => {
            let resolve = resolve.expect("selected repository readiness provider");
            ready().await?;
            let result = tokio::time::timeout(LEGACY_REPOSITORY_TIMEOUT, resolve()).await;
            let observed = match &result {
                Err(_) => LifecycleAuthoringResolution::TimedOut,
                Ok(reply) => observe(reply.as_ref()),
            };
            let commit = lifecycle_legacy_repository_response(observed).map_err(refusal)?;
            persist(&commit).await?;
            Ok(Some(commit))
        }
    }
}
