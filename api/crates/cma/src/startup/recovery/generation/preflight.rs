use super::*;

/// Returns false when the process must stop before it registers a member.
pub(super) async fn before_activation(
    gate: &Gate,
    dependency: &Dependency,
    topology: &Dependency,
    initialize: impl Future<Output = Result<(), String>>,
) -> Result<bool, String> {
    const INCOMPATIBLE: &str =
        "Agent Manager MongoDB topology or billing authority is incompatible";
    tokio::select! {
        biased;
        () = gate.stopped() => return Ok(false),
        () = dependency_failed(topology, dependency) => return Err(INCOMPATIBLE.into()),
        result = verify_provider(dependency, initialize) => {
            result.inspect_err(|_| gate.close_for(DrainCause::StartupStalled))?;
        }
    }
    // A signal may arrive while the provider finishes its last poll.
    if gate.stopping() {
        return Ok(false);
    }
    if dependency.has_failed() || topology.has_failed() {
        return Err(INCOMPATIBLE.into());
    }
    Ok(true)
}

pub(super) async fn verify_provider(
    dependency: &Dependency,
    initialize: impl Future<Output = Result<(), String>>,
) -> Result<(), String> {
    // Initialization consumes the provider checks, so keep the same future
    // alive until its limit, before registering any member.
    let started = Clock::now();
    let result = timeout_at(started + PROVIDER_LIMIT, initialize).await;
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
    if elapsed >= PROVIDER_LIMIT {
        return Err(PREREQUISITE_TIMEOUT.into());
    }
    Ok(())
}
