//! Prepare the original public repository snapshot before Sandbox allocation.

use crate::lifecycle_public_repository_rules::{
    lifecycle_public_owned_allocation, lifecycle_public_pin_matches, lifecycle_public_retry_route,
    LifecyclePublicOwnedAllocation, LifecyclePublicOwnedSandbox, LifecyclePublicPin,
    LifecyclePublicResolution, LifecyclePublicRetryRoute,
};
use crate::lifecycle_readiness_rules::lifecycle_public_initial;
use std::{future::Future, time::Duration};

const PUBLIC_RESOLUTION_TIMEOUT: Duration = Duration::from_secs(30);

pub struct LifecyclePublicRequest<'a> {
    pub task: Option<&'a str>,
    pub sandbox: Option<&'a str>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LifecyclePublicRetry {
    MissingTask,
    Wait,
    Apply(Option<String>),
}

// formal: blocked — Visit the original owner pages and retain exactly one matching Sandbox. | Sandbox Store pages | lifecycle_public_owned_allocation | lifecycle_validation::public_preflight_reads_owner_pages_until_end_or_duplicate
pub async fn public_repository_allocation<Row, Error>(
    operation: &str,
    duplicate: Error,
    mut page: impl AsyncFnMut(Option<String>) -> Result<(Vec<Row>, Option<String>), Error>,
    view: impl for<'a> Fn(&'a Row) -> LifecyclePublicOwnedSandbox<'a>,
) -> Result<Option<String>, Error> {
    let mut cursor = None;
    let mut found: Option<String> = None;
    loop {
        let (rows, next) = page(cursor).await?;
        let rows: Vec<_> = rows.iter().map(&view).collect();
        found = match lifecycle_public_owned_allocation(operation, found.as_deref(), &rows) {
            LifecyclePublicOwnedAllocation::Absent => None,
            LifecyclePublicOwnedAllocation::Found(id) => Some(id.to_owned()),
            LifecyclePublicOwnedAllocation::Duplicate => return Err(duplicate),
        };
        if next.is_none() {
            return Ok(found);
        }
        cursor = next;
    }
}

// formal: blocked — Recover and mark the owned Sandbox before fresh allocation, then qualify the actual provider result. | Sandbox Store, provider and Tokio deadline | lifecycle_public_retry_route, lifecycle_public_pin_matches | lifecycle_validation::public_retry_waits_or_marks_before_applying_the_original_pin
pub async fn public_repository_retry<Error, Reply, ResolveError, Resolve>(
    request: LifecyclePublicRequest<'_>,
    expected: LifecyclePublicPin<'_>,
    recover: impl AsyncFnOnce() -> Result<Option<String>, Error>,
    mark: impl AsyncFnOnce(&str) -> Result<(), Error>,
    enabled: impl FnOnce() -> bool,
    resolve: impl FnOnce() -> Resolve,
    pin: impl for<'a> FnOnce(&'a Reply) -> LifecyclePublicPin<'a>,
) -> Result<LifecyclePublicRetry, Error>
where
    Resolve: Future<Output = Result<Reply, ResolveError>>,
{
    match lifecycle_public_retry_route(request.task, request.sandbox) {
        LifecyclePublicRetryRoute::MissingTask => return Ok(LifecyclePublicRetry::MissingTask),
        LifecyclePublicRetryRoute::UseExisting => return Ok(LifecyclePublicRetry::Apply(None)),
        LifecyclePublicRetryRoute::RecoverOwned => {}
    }
    if let Some(sandbox) = recover().await? {
        mark(&sandbox).await?;
        return Ok(LifecyclePublicRetry::Apply(Some(sandbox)));
    }
    if !enabled() {
        return Ok(LifecyclePublicRetry::Wait);
    }

    let resolved = tokio::time::timeout(PUBLIC_RESOLUTION_TIMEOUT, resolve()).await;
    let observed = match &resolved {
        Err(_) => LifecyclePublicResolution::TimedOut,
        Ok(Err(_)) => LifecyclePublicResolution::Unavailable,
        Ok(Ok(value)) => LifecyclePublicResolution::Resolved(pin(value)),
    };
    if lifecycle_public_pin_matches(expected, observed) {
        Ok(LifecyclePublicRetry::Apply(None))
    } else {
        Ok(LifecyclePublicRetry::Wait)
    }
}

// formal: blocked — Resolve the original repository within the deadline and durably pin the provider-confirmed snapshot before handing it back. | provider archive validator, Tokio deadline, and lifecycle Store | lifecycle_public_initial | lifecycle_validation::public_initial_persists_only_the_confirmed_snapshot
pub async fn public_repository_initial<Repository, Reply, Pin, Error, ResolveError, Resolve>(
    request: LifecyclePublicRequest<'_>,
    enabled: bool,
    repository: Option<&Repository>,
    unavailable: Error,
    resolve: impl FnOnce(&Repository) -> Resolve,
    archive: impl FnOnce(Reply) -> Option<Pin>,
    persist: impl AsyncFnOnce(&Pin) -> Result<(), Error>,
) -> Result<Option<Pin>, Error>
where
    Resolve: Future<Output = Result<Reply, ResolveError>>,
{
    if !lifecycle_public_initial(request.task.is_some(), request.sandbox.is_some(), enabled) {
        return Ok(None);
    }
    let repository = repository.ok_or(unavailable)?;
    let Ok(Ok(resolved)) =
        tokio::time::timeout(PUBLIC_RESOLUTION_TIMEOUT, resolve(repository)).await
    else {
        return Ok(None);
    };
    let Some(pin) = archive(resolved) else {
        return Ok(None);
    };
    persist(&pin).await?;
    Ok(Some(pin))
}
