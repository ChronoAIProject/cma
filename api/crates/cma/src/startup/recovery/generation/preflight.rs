use super::*;

pub(super) async fn before_activation(
    gate: &Gate,
    dependency: &Dependency,
    topology: &Dependency,
    initialize: impl Future<Output = Result<(), String>>,
) -> Result<Option<Duration>, String> {
    const INCOMPATIBLE: &str =
        "Agent Manager MongoDB topology or billing authority is incompatible";
    let remaining = tokio::select! {
        biased;
        () = gate.stopped() => return Ok(None),
        () = dependency_failed(topology, dependency) => return Err(INCOMPATIBLE.into()),
        result = verify_provider(dependency, initialize) => {
            result.inspect_err(|_| gate.close_for(DrainCause::StartupStalled))?
        }
    };
    // A signal may arrive while the provider finishes its last poll.
    if gate.stopping() {
        return Ok(None);
    }
    if dependency.has_failed() || topology.has_failed() {
        return Err(INCOMPATIBLE.into());
    }
    Ok(Some(remaining))
}

pub(super) async fn verify_provider(
    dependency: &Dependency,
    initialize: impl Future<Output = Result<(), String>>,
) -> Result<Duration, String> {
    // Initialization consumes the provider checks. Keep the same future alive
    // for one extra window on slow starts, before registering any member.
    let started = Clock::now();
    let limit = PREREQUISITE_LIMIT * 2;
    let result = timeout_at(started + limit, initialize).await;
    let elapsed = started.elapsed();
    if elapsed >= PREREQUISITE_LIMIT {
        tracing::warn!(
            phase = "provider_verification",
            elapsed_ms = elapsed.as_millis() as u64,
            "Slow provider preflight"
        );
    }
    result
        .map_err(|_| PREREQUISITE_TIMEOUT)?
        .inspect_err(|_| dependency.incompatible())?;
    // Tokio can poll a ready result before the elapsed deadline on a delayed wake.
    if elapsed >= limit {
        return Err(PREREQUISITE_TIMEOUT.into());
    }
    let budget = if elapsed < PREREQUISITE_LIMIT {
        PREREQUISITE_LIMIT
    } else {
        limit
    };
    Ok(budget - elapsed)
}
