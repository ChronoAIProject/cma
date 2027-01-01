use crate::replay_rules::{
    replay_read_before_deadline, replay_retry, replay_timeout, ReplayRetryBudget, ReplayTimeout,
};
use crate::stream_telemetry::CloseReason;
use cma_conversation_service::agent_command_service::{
    CommandAdmissionError, ObservedResponseReadError,
};
use layer2_core::sandbox::{
    agent_io::{AgentResponseReading, CommandReceiptView},
    agent_observation::AgentObservationSubscription,
    AgentEventStreamAuthorization, AgentReadError, AgentResponseObservationError,
};
use sha2::{Digest, Sha256};
use std::{future::Future, pin::Pin};
use tokio::time::Instant;

pub(crate) fn recover_after_custody_loss(
    authorization: &mut AgentEventStreamAuthorization,
    observation: Option<&AgentObservationSubscription>,
    error: &AgentReadError,
) -> bool {
    matches!(error, AgentReadError::Unavailable(_))
        && observation.is_some_and(AgentObservationSubscription::custody_lost)
        && authorization.use_personal_durable_reads()
}

type ReadAttempt<'a, T> = Pin<Box<dyn Future<Output = Result<T, ReadFailure>> + Send + 'a>>;

pub(super) fn indexed_read_key(
    reading: &AgentResponseReading,
    next: Option<u64>,
    authorization: &AgentEventStreamAuthorization,
) -> Result<[u8; 32], ReadFailure> {
    let input = serde_json::to_vec(&(
        reading,
        next,
        authorization.is_personal_owner(),
        authorization.includes_bound_response_tools(),
    ))
    .map_err(|_| ReadFailure::Projection)?;
    Ok(Sha256::digest(input).into())
}

// formal: blocked — Tokio Instant, timeout_at and boxed async read futures supply facts to the checked read deadline, grant expiry and retry budget rules. | capture_and_custody_recovery_share_one_extra_read_in_both_orders
pub(super) async fn read_cycle<C, T>(
    context: &mut C,
    deadline: Instant,
    grant_deadline: Option<Instant>,
    mut read: impl for<'a> FnMut(&'a mut C) -> ReadAttempt<'a, T>,
    mut on_error: impl FnMut(&mut C, &ReadFailure, bool) -> bool,
) -> Result<T, ReadFailure> {
    let timeout =
        || match replay_timeout(grant_deadline.map(|expires| Instant::now().cmp(&expires))) {
            ReplayTimeout::ExpiredGrant => ReadFailure::Expired,
            ReplayTimeout::ReadDeadline => ReadFailure::Deadline,
        };
    let mut budget = ReplayRetryBudget::Available;
    loop {
        let result = if replay_read_before_deadline(Instant::now().cmp(&deadline)) {
            tokio::time::timeout_at(deadline, read(context))
                .await
                .unwrap_or_else(|_| Err(timeout()))
        } else {
            Err(timeout())
        };
        let failure = match result {
            Ok(value) if replay_read_before_deadline(Instant::now().cmp(&deadline)) => {
                return Ok(value);
            }
            Ok(_) => timeout(),
            Err(failure) => failure,
        };
        let before_deadline = replay_read_before_deadline(Instant::now().cmp(&deadline));
        let available = replay_retry(budget, before_deadline, true).is_some();
        let retry = on_error(context, &failure, available);
        let Some(next_budget) = replay_retry(budget, before_deadline, retry) else {
            return Err(failure);
        };
        budget = next_budget;
    }
}

pub(super) enum ReadFailure {
    Command(CommandAdmissionError),
    Header(AgentReadError),
    Source(AgentReadError),
    Release(AgentReadError),
    SourceAndRelease {
        source: AgentReadError,
        release: AgentReadError,
    },
    Receipt,
    Projection,
    Pagination,
    ReviewRequired,
    Deadline,
    Expired,
}

impl From<ObservedResponseReadError> for ReadFailure {
    fn from(value: ObservedResponseReadError) -> Self {
        match value {
            ObservedResponseReadError::Command(error) => Self::Command(error),
            ObservedResponseReadError::Header(error) => Self::Header(error),
        }
    }
}

impl From<AgentResponseObservationError> for ReadFailure {
    fn from(value: AgentResponseObservationError) -> Self {
        match value {
            AgentResponseObservationError::Authorization(error) => Self::Header(error),
            AgentResponseObservationError::Source(AgentReadError::CommandOutputMismatch) => {
                Self::ReviewRequired
            }
            AgentResponseObservationError::Source(error) => Self::Source(error),
            AgentResponseObservationError::Release(error) => Self::Release(error),
            AgentResponseObservationError::SourceAndRelease { source, release } => {
                Self::SourceAndRelease { source, release }
            }
        }
    }
}
impl ReadFailure {
    pub fn stream_code(&self) -> &'static str {
        if matches!(self, Self::ReviewRequired) {
            super::review::CODE
        } else {
            "response_observation_unavailable"
        }
    }

    pub fn advanced(&self) -> bool {
        matches!(self, Self::Source(AgentReadError::CaptureAdvanced))
    }

    pub fn close_reason(&self) -> CloseReason {
        match self {
            Self::Command(error) => CloseReason::command(error),
            Self::Header(error) | Self::Source(error) | Self::Release(error) => {
                CloseReason::read(error)
            }
            Self::SourceAndRelease { release, .. } => CloseReason::read(release),
            Self::Deadline => CloseReason::DependencyError,
            Self::Expired => CloseReason::AuthorizationUnavailable,
            Self::Pagination => CloseReason::PaginationRequired,
            Self::ReviewRequired => CloseReason::ServerError,
            Self::Receipt | Self::Projection => CloseReason::ServerError,
        }
    }

    pub fn diagnostic(&self) -> FailureDiagnostic {
        let (stage, category) = match self {
            Self::Command(error) => ("command_read", CloseReason::command(error).label()),
            Self::Header(error) => ("header_read", read_category(error)),
            Self::Source(error) if self.advanced() => ("capture_open", read_category(error)),
            Self::Source(error) => ("source_projection", read_category(error)),
            Self::SourceAndRelease {
                source: AgentReadError::CaptureAdvanced,
                ..
            } => ("capture_open", "capture_advanced"),
            Self::SourceAndRelease { source, .. } => ("source_projection", read_category(source)),
            Self::Release(error) => ("refresh_authorization", read_category(error)),
            Self::Receipt => ("receipt_check", "receipt_mismatch"),
            Self::Projection => ("source_projection", "invalid_projection"),
            Self::Pagination => ("source_projection", "pagination_required"),
            Self::ReviewRequired => ("command_read", super::review::CODE),
            Self::Deadline => ("refresh", "deadline"),
            Self::Expired => ("refresh_authorization", "expired"),
        };
        let release = match self {
            Self::SourceAndRelease { release, .. } => Some(read_category(release)),
            Self::Release(error) => Some(read_category(error)),
            _ => None,
        };
        FailureDiagnostic {
            stage,
            category,
            release,
        }
    }
}

pub(super) fn read_category(error: &AgentReadError) -> &'static str {
    match error {
        AgentReadError::CaptureAdvanced => "capture_advanced",
        AgentReadError::Corrupt(_) => "integrity",
        other => CloseReason::read(other).label(),
    }
}

pub(super) fn custody(observation: Option<&AgentObservationSubscription>) -> &'static str {
    match observation {
        Some(observation) if observation.custody_lost() => "lost",
        Some(_) => "held",
        None => "none",
    }
}

#[derive(Debug)]
pub(super) struct FailureDiagnostic {
    pub(super) stage: &'static str,
    pub(super) category: &'static str,
    release: Option<&'static str>,
}

impl From<(&'static str, &'static str)> for FailureDiagnostic {
    fn from((stage, category): (&'static str, &'static str)) -> Self {
        Self {
            stage,
            category,
            release: None,
        }
    }
}

pub(super) struct ObservationFailures {
    command: Option<String>,
    request_id: Option<String>,
    method: &'static str,
    after: Option<u64>,
    started: Instant,
    recovery_recorded: bool,
}

impl ObservationFailures {
    #[cfg(feature = "test-support")]
    pub(super) fn request_id(&self) -> Option<String> {
        self.request_id.clone()
    }

    pub fn new(request_id: Option<&str>, post: bool, after: Option<u64>) -> Self {
        Self {
            command: None,
            request_id: request_id.map(str::to_owned),
            method: if post { "POST" } else { "GET" },
            after,
            started: Instant::now(),
            recovery_recorded: false,
        }
    }

    pub fn bind(&mut self, receipt: &CommandReceiptView) {
        let digest = Sha256::digest(receipt.command_id.to_string().as_bytes());
        self.command = Some(format!("{:x}", digest)[..24].to_owned());
    }

    pub fn capture_span(&self, next: u64) -> tracing::Span {
        tracing::debug_span!(
            "responses_v2_capture",
            request_id = self.request_id.as_deref(),
            correlation = self.command.as_deref(),
            method = self.method,
            next,
        )
    }

    pub fn record_open(&mut self, failure: (&'static str, &'static str)) {
        let next = self.after.map_or(0, |after| after.saturating_add(1));
        self.record("open", next, failure, "none", None, None);
    }

    pub fn record(
        &mut self,
        path: &'static str,
        next: u64,
        failure: impl Into<FailureDiagnostic>,
        custody: &'static str,
        recovery: Option<&'static str>,
        deadlines: Option<(Instant, Option<Instant>)>,
    ) {
        let rejected = layer2_core::dependency_diagnostics::response_integrity::take();
        let disposition = if recovery.is_some() {
            if self.recovery_recorded {
                return;
            }
            self.recovery_recorded = true;
            "first"
        } else {
            "closing"
        };
        let failure = failure.into();
        let rejected = rejected
            .filter(|_| failure.stage == "source_projection" && failure.category == "integrity");
        let instance = std::env::var("HOSTNAME")
            .ok()
            .map(|name| format!("{:x}", Sha256::digest(name.as_bytes()))[..24].to_owned());
        let now = Instant::now();
        let remaining_ms =
            |deadline: Instant| deadline.saturating_duration_since(now).as_millis() as u64;
        tracing::warn!(
            correlation = self.command.as_deref(),
            request_id = self.request_id.as_deref(),
            method = self.method,
            instance = instance.as_deref().unwrap_or("unknown"),
            source = option_env!("CHRONO_BUILD_SHA").unwrap_or("development"),
            path,
            initial_after = self.after,
            next,
            stage = failure.stage,
            category = failure.category,
            proof_branch = rejected.map(|site| tracing::field::debug(site.branch)),
            proof_file = rejected.map(|site| site.file),
            proof_line = rejected.map(|site| site.line),
            release_category = failure.release,
            custody,
            disposition,
            recovery,
            elapsed_ms = now.saturating_duration_since(self.started).as_millis() as u64,
            read_remaining_ms = deadlines.map(|(read, _)| remaining_ms(read)),
            grant_remaining_ms = deadlines.and_then(|(_, grant)| grant.map(remaining_ms)),
            "Responses v2 observation failure"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::VecDeque, sync::Arc, time::Duration};

    #[tokio::test]
    async fn only_source_integrity_failures_report_the_first_proof_without_its_payload() {
        use layer2_core::dependency_diagnostics::response_integrity::{scope, Branch};
        #[derive(Clone, Default)]
        struct Log(Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Log {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .json()
            .with_writer(move || writer.clone())
            .finish();
        scope(async {
            tracing::subscriber::with_default(subscriber, || {
                let mut failures = ObservationFailures::new(None, true, None);
                let corrupt = || AgentReadError::Corrupt("private synthetic detail".into());
                for failure in [
                    ReadFailure::Release(corrupt()),
                    ReadFailure::Source(corrupt()),
                ] {
                    Branch::Checkpoint.record();
                    Branch::Projection.record();
                    failures.record("paged", 5, failure.diagnostic(), "held", None, None);
                }
                failures.record(
                    "paged",
                    6,
                    ReadFailure::Source(corrupt()).diagnostic(),
                    "held",
                    None,
                    None,
                );
            });
        })
        .await;
        let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        assert!(!text.contains("private synthetic detail"));
        let rows: Vec<serde_json::Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows.len(), 3);
        assert!(rows[0]["fields"]["proof_branch"].is_null());
        assert_eq!(rows[1]["fields"]["proof_branch"], "Checkpoint");
        assert_eq!(rows[1]["fields"]["proof_file"], "read_cycle.rs");
        assert!(rows[1]["fields"]["proof_line"].is_u64());
        assert!(rows[2]["fields"]["proof_branch"].is_null());
    }

    fn advanced() -> ReadFailure {
        ReadFailure::Source(AgentReadError::CaptureAdvanced)
    }

    fn custody_lost() -> ReadFailure {
        ReadFailure::Header(AgentReadError::Unavailable("custody ended".into()))
    }

    #[tokio::test]
    async fn capture_and_custody_recovery_share_one_extra_read_in_both_orders() {
        for failures in [
            [advanced(), custody_lost()],
            [custody_lost(), advanced()],
            [advanced(), advanced()],
        ] {
            let mut captures = VecDeque::from(failures);
            let mut permits = Vec::new();
            let result = read_cycle(
                &mut captures,
                Instant::now() + Duration::from_secs(15),
                None,
                |captures| {
                    Box::pin(async { Err::<(), _>(captures.pop_front().expect("third capture")) })
                },
                |_, _, available| {
                    permits.push(available);
                    available
                },
            )
            .await;
            assert!(result.is_err());
            assert_eq!(permits, [true, false]);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn recapture_uses_remaining_time_and_does_not_install_after_deadline() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(15);
        let mut calls = 0;
        let result = read_cycle(
            &mut calls,
            deadline,
            None,
            |calls| {
                Box::pin(async {
                    *calls += 1;
                    if *calls == 1 {
                        tokio::time::sleep(Duration::from_secs(14)).await;
                        return Err(advanced());
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    Ok(())
                })
            },
            |_, failure, available| available && failure.advanced(),
        )
        .await;
        assert_eq!(calls, 2);
        assert!(matches!(result, Err(ReadFailure::Deadline)));
        assert_eq!(Instant::now(), deadline);
    }

    #[tokio::test(start_paused = true)]
    async fn expired_grant_takes_precedence_over_read_deadline() {
        let deadline = Instant::now();
        let result: Result<(), _> = read_cycle(
            &mut (),
            deadline,
            Some(deadline),
            |_| panic!("a read cannot start at its deadline"),
            |_, failure, available| {
                assert!(matches!(failure, ReadFailure::Expired));
                assert!(!available);
                true
            },
        )
        .await;
        assert!(matches!(result, Err(ReadFailure::Expired)));
    }
}
