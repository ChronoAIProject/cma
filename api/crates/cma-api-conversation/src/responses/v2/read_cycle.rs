use crate::replay_rules::{
    diagnostic_cursor, diagnostic_delivery, diagnostic_fields, diagnostic_method, diagnostic_site,
    read_action, read_advanced, read_category_name, read_custody, read_recovery, read_stream_code,
    replay_read_before_deadline, replay_retry, replay_timeout, source_observation,
    DiagnosticDelivery, DiagnosticSource, ReadAction, ReadFault, ReplayRetryBudget, ReplayTimeout,
    ResponseReadFailure,
};
use crate::stream_telemetry::CloseReason;
use layer2_core::sandbox::{
    agent_io::{
        AgentResponseReading, CommandAdmissionError, CommandReceiptView, ObservedResponseReadError,
    },
    agent_observation::AgentObservationSubscription,
    AgentEventStreamAuthorization, AgentReadError, AgentResponseObservationError,
};
use sha2::{Digest, Sha256};
use std::{future::Future, pin::Pin};
use tokio::time::Instant;

// formal: core — Try durable recovery only after a lost subscription and a dependency failure. | replay_rules::read_recovery
pub(crate) fn recover_after_custody_loss(
    authorization: &mut AgentEventStreamAuthorization,
    observation: Option<&AgentObservationSubscription>,
    error: &AgentReadError,
) -> bool {
    can_recover(error, observation) && authorization.use_personal_durable_reads()
}

// formal: no decision — Project the original Agent read failure variant.
pub(super) fn read_fault(error: &AgentReadError) -> ReadFault {
    match error {
        AgentReadError::NotFound => ReadFault::Missing,
        AgentReadError::CommandOutputMismatch => ReadFault::Mismatch,
        AgentReadError::CaptureAdvanced => ReadFault::Advanced,
        AgentReadError::Corrupt(_) => ReadFault::Integrity,
        AgentReadError::Unavailable(_) => ReadFault::Dependency,
        _ => ReadFault::Other,
    }
}

// formal: core — Read the exact subscription custody state and preserve the original read error. | replay_rules::read_recovery
pub(super) fn can_recover(
    error: &AgentReadError,
    observation: Option<&AgentObservationSubscription>,
) -> bool {
    let lost = observation.map(AgentObservationSubscription::custody_lost);
    read_recovery(read_fault(error), lost)
}

type ReadAttempt<'a, T> = Pin<Box<dyn Future<Output = Result<T, ReadFailure>> + Send + 'a>>;

// formal: no decision — Encode the original reading, cursor and authority and hash the complete encoding.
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

pub(super) type ReadFailure = ResponseReadFailure<CommandAdmissionError, AgentReadError>;

impl From<ObservedResponseReadError> for ReadFailure {
    // formal: no decision — Preserve the original command or header failure.
    fn from(value: ObservedResponseReadError) -> Self {
        match value {
            ObservedResponseReadError::Command(error) => Self::Command(error),
            ObservedResponseReadError::Header(error) => Self::Header(error),
        }
    }
}

impl From<AgentResponseObservationError> for ReadFailure {
    // formal: core — Treat an output mismatch from the source as a review hold. | replay_rules::source_observation
    fn from(value: AgentResponseObservationError) -> Self {
        match value {
            AgentResponseObservationError::Authorization(error) => Self::Header(error),
            AgentResponseObservationError::Source(error) => {
                match source_observation(read_fault(&error), error) {
                    Ok(error) => Self::Source(error),
                    Err(()) => Self::ReviewRequired,
                }
            }
            AgentResponseObservationError::Release(error) => Self::Release(error),
            AgentResponseObservationError::SourceAndRelease { source, release } => {
                Self::SourceAndRelease { source, release }
            }
        }
    }
}
impl ReadFailure {
    // formal: core — Publish only the selected review or observation failure code. | replay_rules::read_stream_code
    pub fn stream_code(&self) -> &'static str {
        read_stream_code(self)
    }

    // formal: core — Only an advanced source without a failed release can be recaptured. | replay_rules::read_advanced
    pub fn advanced(&self) -> bool {
        let source = match self {
            Self::Source(error) => Some(read_fault(error)),
            _ => None,
        };
        read_advanced(source)
    }

    // formal: no decision — Borrow the original error payloads for the shared failure rule.
    fn borrowed(&self) -> ResponseReadFailure<&CommandAdmissionError, &AgentReadError> {
        match self {
            Self::Command(error) => ResponseReadFailure::Command(error),
            Self::Header(error) => ResponseReadFailure::Header(error),
            Self::Source(error) => ResponseReadFailure::Source(error),
            Self::Release(error) => ResponseReadFailure::Release(error),
            Self::SourceAndRelease { source, release } => {
                ResponseReadFailure::SourceAndRelease { source, release }
            }
            Self::Receipt => ResponseReadFailure::Receipt,
            Self::Projection => ResponseReadFailure::Projection,
            Self::Pagination => ResponseReadFailure::Pagination,
            Self::ReviewRequired => ResponseReadFailure::ReviewRequired,
            Self::Deadline => ResponseReadFailure::Deadline,
            Self::Expired => ResponseReadFailure::Expired,
        }
    }

    // formal: core — Classify the selected original failure, including release after source failure. | replay_rules::read_action
    pub fn close_reason(&self) -> CloseReason {
        match read_action(self.borrowed()) {
            ReadAction::Command(error) => CloseReason::command(error),
            ReadAction::Read(error) => CloseReason::read(error),
            ReadAction::Deadline => CloseReason::DependencyError,
            ReadAction::Expired => CloseReason::AuthorizationUnavailable,
            ReadAction::Page => CloseReason::PaginationRequired,
            ReadAction::Review | ReadAction::Server => CloseReason::ServerError,
        }
    }

    // formal: core — Keep the source category and independent release outcome for the complete failure. | replay_rules::diagnostic_fields
    pub fn diagnostic(&self) -> FailureDiagnostic {
        let source = match self {
            Self::Command(error) => DiagnosticSource::Command(CloseReason::command(error).label()),
            Self::Header(error) => DiagnosticSource::Header(read_category(error)),
            Self::Source(error) => DiagnosticSource::Source(read_category(error)),
            Self::SourceAndRelease { source, release } => {
                DiagnosticSource::Both(read_category(source), read_category(release))
            }
            Self::Release(error) => DiagnosticSource::Release(read_category(error)),
            Self::Receipt => DiagnosticSource::Receipt,
            Self::Projection => DiagnosticSource::Projection,
            Self::Pagination => DiagnosticSource::Pagination,
            Self::ReviewRequired => DiagnosticSource::Review,
            Self::Deadline => DiagnosticSource::Deadline,
            Self::Expired => DiagnosticSource::Expired,
        };
        let fields = diagnostic_fields(source);
        FailureDiagnostic {
            stage: fields.stage,
            category: fields.category,
            release: fields.release,
        }
    }
}

// formal: core — Preserve the specialized source categories and the general reader label. | replay_rules::read_category_name
pub(super) fn read_category(error: &AgentReadError) -> &'static str {
    read_category_name(read_fault(error), CloseReason::read(error).label())
}

// formal: core — Report the observed custody state without manufacturing an absent subscription. | replay_rules::read_custody
pub(super) fn custody(observation: Option<&AgentObservationSubscription>) -> &'static str {
    read_custody(observation.map(AgentObservationSubscription::custody_lost))
}

#[derive(Debug)]
pub(super) struct FailureDiagnostic {
    pub(super) stage: &'static str,
    pub(super) category: &'static str,
    release: Option<&'static str>,
}

impl From<(&'static str, &'static str)> for FailureDiagnostic {
    // formal: no decision — Copy the supplied diagnostic pair without a release error.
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

    // formal: core — Preserve the original request method and observed inputs. | replay_rules::diagnostic_method
    pub fn new(request_id: Option<&str>, post: bool, after: Option<u64>) -> Self {
        Self {
            command: None,
            request_id: request_id.map(str::to_owned),
            method: diagnostic_method(post),
            after,
            started: Instant::now(),
            recovery_recorded: false,
        }
    }

    // formal: no decision — Record the original command correlation using the existing digest.
    pub fn bind(&mut self, receipt: &CommandReceiptView) {
        let digest = Sha256::digest(receipt.command_id.to_string().as_bytes());
        self.command = Some(format!("{:x}", digest)[..24].to_owned());
    }

    // formal: no decision — Attach the observed cursor and original HTTP correlation.
    pub fn capture_span(&self, next: u64) -> tracing::Span {
        tracing::debug_span!(
            "responses_v2_capture",
            request_id = self.request_id.as_deref(),
            correlation = self.command.as_deref(),
            method = self.method,
            next,
        )
    }

    // formal: core — Record the first undelivered cursor with the original saturation bound. | replay_rules::diagnostic_cursor
    pub fn record_open(&mut self, failure: (&'static str, &'static str)) {
        let next = diagnostic_cursor(self.after);
        self.record("open", next, failure, "none", None, None);
    }

    // formal: core — Emit only the first recovery and disclose the proof site only for source integrity. | replay_rules::diagnostic_delivery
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
        let disposition = match diagnostic_delivery(self.recovery_recorded, recovery) {
            DiagnosticDelivery::Ignore => return,
            DiagnosticDelivery::First => {
                self.recovery_recorded = true;
                "first"
            }
            DiagnosticDelivery::Closing => "closing",
        };
        let failure = failure.into();
        let rejected = rejected.filter(|_| diagnostic_site(failure.stage, failure.category));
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
