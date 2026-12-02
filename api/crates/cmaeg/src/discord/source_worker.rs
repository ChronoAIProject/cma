//! One source's reconnect loop. A fresh lease is acquired for every attempt.
use super::{
    source_retry::{ResolutionRetry, ResolutionRetryPolicy},
    status::{FailureCode, NativeDiscordConnectionStatus, StatusAttempt, StatusRegistry},
    EndReason, GatewayEnd, GatewayError,
};
use futures_util::future::BoxFuture;
use std::{sync::Arc, time::Duration};
use tokio::{sync::watch, time::Instant};

pub(super) trait SourcePort: Send + Sync {
    fn replica_mode(&self) -> bool {
        false
    }
    /// Return the current eligible source revision; no credential is returned.
    fn revision<'a>(&'a self, record: &'a str) -> BoxFuture<'a, Result<String, GatewayError>>;
    fn connect<'a>(
        &'a self,
        record: &'a str,
        recovery_revision: Option<&'a str>,
        stop: watch::Receiver<bool>,
        status: StatusAttempt,
    ) -> BoxFuture<'a, Attempt>;
}
pub(super) struct Attempt {
    pub result: Result<GatewayEnd, GatewayError>,
    pub cooldown: Duration,
}
struct IntentRecovery {
    revision: String,
    failures: u32,
    check_at: Instant,
}
#[derive(Clone, Copy)]
pub(super) struct Timing {
    pub poll: Duration,
    pub retry: Duration,
    pub stop: Duration,
    pub resolution_retry: ResolutionRetryPolicy,
}
impl Default for Timing {
    fn default() -> Self {
        Self {
            poll: Duration::from_secs(10),
            retry: Duration::from_secs(5),
            stop: Duration::from_secs(5),
            resolution_retry: ResolutionRetryPolicy::Fixed,
        }
    }
}
pub(super) async fn run(
    port: Arc<dyn SourcePort>,
    record: String,
    mut shutdown: watch::Receiver<bool>,
    timing: Timing,
    statuses: StatusRegistry,
) {
    let mut status = statuses.begin(&record, None);
    let mut terminal_revision: Option<(String, NativeDiscordConnectionStatus)> = None;
    let mut intent_recovery: Option<IntentRecovery> = None;
    let mut status_revision = None;
    // Resolution failure changes the current attempt, not the revision that
    // owns its history. Keep that tag until a successful read replaces it.
    let mut last_known_revision = None;
    let mut failures = 0u32;
    let mut resolution_retry = ResolutionRetry::new(timing.resolution_retry, timing.poll);
    loop {
        if *shutdown.borrow() {
            break;
        }
        let revision = tokio::select! {
            changed = shutdown.changed() => { if changed.is_err() || *shutdown.borrow() { break; } else { continue; } },
            revision = observed_revision(port.as_ref(), &record, "preconnect") => revision,
        };
        let revision = match revision {
            Ok(revision) => {
                resolution_retry.reset();
                revision
            }
            Err(error) => {
                let delay =
                    resolution_retry.refused(error, || uuid::Uuid::new_v4().as_u128() as u64);
                metrics::histogram!(
                    "cmaeg_discord_source_resolution_retry_delay_seconds",
                    "policy" => timing.resolution_retry.label()
                )
                .record(delay.as_secs_f64());
                status = statuses.begin(&record, last_known_revision.as_deref());
                status_revision = None;
                status.finish(error.into(), false, delay);
                if stopped(&mut shutdown, delay).await {
                    break;
                }
                continue;
            }
        };
        last_known_revision = Some(revision.clone());
        if intent_recovery
            .as_ref()
            .is_some_and(|recovery| recovery.revision != revision)
        {
            intent_recovery = None;
        }
        if let Some((_, snapshot)) = terminal_revision
            .as_ref()
            .filter(|(saved, _)| saved == &revision)
        {
            if status_revision.as_ref() != Some(&revision) {
                status = statuses.begin(&record, Some(&revision));
                status.restore_terminal(snapshot);
                status_revision = Some(revision.clone());
            }
            status.poll();
            if stopped(&mut shutdown, timing.poll).await {
                break;
            }
            continue;
        }
        if let Some(recovery) = &intent_recovery {
            let wait = recovery.check_at.saturating_duration_since(Instant::now());
            if !wait.is_zero() {
                status.poll();
                if stopped(&mut shutdown, wait.min(timing.poll)).await {
                    break;
                }
                continue;
            }
        }
        status = statuses.begin(&record, Some(&revision));
        status_revision = Some(revision.clone());
        let (stop, receiver) = watch::channel(false);
        let recovering = intent_recovery.is_some();
        let attempt = port.connect(
            &record,
            recovering.then_some(revision.as_str()),
            receiver,
            status.clone(),
        );
        tokio::pin!(attempt);
        // Polling authority is independent of the socket future; neither blocks
        // the other. Routing removal is also an eligibility revocation.
        let authority = async {
            loop {
                tokio::time::sleep(timing.poll).await;
                match observed_revision(port.as_ref(), &record, "active").await {
                    Ok(current) if current == revision => {
                        status.poll();
                    }
                    _ => return,
                }
            }
        };
        tokio::pin!(authority);
        let outcome = tokio::select! {
            result = &mut attempt => Some(result),
            _ = &mut authority => None,
            _ = shutdown.changed() => None,
        };
        let Some(outcome) = outcome else {
            let shutting_down = *shutdown.borrow() || shutdown.has_changed().is_err();
            if !shutting_down {
                status.failure(FailureCode::AuthorityRevoked);
            }
            let _ = stop.send(true);
            let _ = tokio::time::timeout(timing.stop, &mut attempt).await;
            if *shutdown.borrow() || shutdown.has_changed().is_err() {
                break;
            }
            status.finish(FailureCode::AuthorityRevoked, false, Duration::ZERO);
            failures = 0;
            continue;
        };
        let terminal = match &outcome.result {
            Ok(end) => {
                !end.retryable()
                    && !matches!(
                        end.reason,
                        EndReason::Stopped
                            | EndReason::AuthorityRevoked
                            | EndReason::DisallowedIntents
                    )
            }
            Err(
                GatewayError::InvalidConfiguration
                | GatewayError::Authentication
                | GatewayError::MissingMessageContentIntent
                | GatewayError::Protocol,
            ) => true,
            _ => false,
        };
        let (disallowed, ready) = match &outcome.result {
            Ok(end) => (
                end.reason == EndReason::DisallowedIntents,
                end.checkpoint.is_some(),
            ),
            Err(_) => (false, false),
        };
        let recheck =
            disallowed || matches!(outcome.result, Err(GatewayError::MessageContentUnconfirmed));
        if !recheck && (terminal || ready) {
            intent_recovery = None;
        }
        failures = failures.saturating_add(1);
        let delay = if recheck {
            let recovery = intent_recovery.get_or_insert_with(|| IntentRecovery {
                revision: revision.clone(),
                failures: 0,
                check_at: Instant::now(),
            });
            recovery.failures = recovery.failures.saturating_add(1);
            let delay = message_content_delay(recovery.failures).max(outcome.cooldown);
            recovery.check_at = Instant::now() + delay;
            delay
        } else if port.replica_mode()
            && !recovering
            && matches!(outcome.result, Err(GatewayError::Authority))
            && status.failure_code() == Some(FailureCode::LeaseContended)
        {
            Duration::from_secs(1).max(outcome.cooldown)
        } else {
            retry_delay(&outcome, failures, timing.retry)
        };
        let code = match &outcome.result {
            Ok(end) => end.reason.into(),
            Err(error) => (*error).into(),
        };
        status.finish(code, terminal, delay);
        if terminal {
            let snapshot = statuses.view(&record, Some(&revision));
            terminal_revision = Some((revision.clone(), snapshot));
        }
        // Continue checking eligibility while the Discord REST probe backs off.
        let sleep = if recheck {
            delay.min(timing.poll)
        } else {
            delay
        };
        if stopped(&mut shutdown, sleep).await {
            break;
        }
    }
    status.stopped();
}

fn message_content_delay(failures: u32) -> Duration {
    Duration::from_secs((10u64 << failures.saturating_sub(1).min(5)).min(300))
}

async fn observed_revision(
    port: &dyn SourcePort,
    record: &str,
    phase: &'static str,
) -> Result<String, GatewayError> {
    let revision = port.revision(record).await;
    let result = match revision {
        Ok(_) => "ok",
        Err(GatewayError::Authority) => "authority",
        Err(_) => "other_error",
    };
    metrics::counter!("cmaeg_discord_source_revision_total", "phase" => phase, "result" => result)
        .increment(1);
    revision
}
fn retry_delay(attempt: &Attempt, failures: u32, base: Duration) -> Duration {
    if matches!(attempt.result, Err(GatewayError::SessionLimitUnavailable)) {
        let jitter = uuid::Uuid::new_v4().as_u128() as u64;
        return session_limit_delay(failures, jitter).max(attempt.cooldown);
    }
    let minimum = match &attempt.result {
        Ok(end) => end.retry_after,
        // Authority refusals remain repairable. Only proved replica lease
        // contention takes the short retry above; other refusals back off.
        Err(GatewayError::Authority) => Duration::from_secs(30),
        Err(GatewayError::RateLimited) => Duration::from_secs(60),
        _ => Duration::ZERO,
    };
    base.saturating_mul(1u32 << failures.saturating_sub(1).min(4))
        .min(Duration::from_secs(60))
        .max(minimum)
        .max(attempt.cooldown)
}
// Positive jitter preserves a minimum delay even when discovery refuses before
// opening a socket. The plateau retains jitter rather than synchronizing bots.
fn session_limit_delay(failures: u32, jitter: u64) -> Duration {
    let floor_ms = 5_000u64 << failures.saturating_sub(1).min(3);
    Duration::from_millis(floor_ms + jitter % (floor_ms / 2 + 1))
}
pub(super) async fn stopped(stop: &mut watch::Receiver<bool>, delay: Duration) -> bool {
    if *stop.borrow() {
        return true;
    }
    tokio::select! {
        _ = tokio::time::sleep(delay) => false,
        changed = stop.changed() => changed.is_err() || *stop.borrow(),
    }
}

#[cfg(test)]
#[path = "source_worker_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "source_discovery_recovery_tests.rs"]
mod recovery_tests;

#[cfg(test)]
#[path = "source_resolution_retry_tests.rs"]
mod resolution_retry_tests;
