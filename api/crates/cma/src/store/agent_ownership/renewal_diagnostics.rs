use layer2_core::agent_ownership::OwnershipToken;
use mongodb::error::{Error, ErrorKind, WriteFailure, TRANSIENT_TRANSACTION_ERROR};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::time::Instant;

pub(super) struct RenewalDiagnostic<'a> {
    token: &'a OwnershipToken,
    batch: Option<&'a [OwnershipToken]>,
    phase: &'static str,
    last_driver_error: Option<DriverFailure>,
    finished: bool,
    timing: Option<RenewalTiming>,
}

struct RenewalTiming {
    started: Instant,
    deadline: Instant,
    attempts: usize,
    backoff: Duration,
}

impl<'a> RenewalDiagnostic<'a> {
    pub(super) fn new(token: &'a OwnershipToken) -> Self {
        Self {
            token,
            batch: None,
            phase: "start_session",
            last_driver_error: None,
            finished: false,
            timing: None,
        }
    }

    pub(super) fn for_batch(tokens: &'a [OwnershipToken]) -> Self {
        // The batch has already passed Chunk::new's nonempty and member checks.
        let mut diagnostic = Self::new(&tokens[0]);
        diagnostic.batch = Some(tokens);
        diagnostic
    }

    pub(super) fn token(&self) -> &'a OwnershipToken {
        self.token
    }

    pub(super) fn phase(&mut self, phase: &'static str) {
        self.phase = phase;
    }

    pub(super) fn observe_admission(&mut self, started: Instant, deadline: Instant) {
        self.timing = Some(RenewalTiming {
            started,
            deadline,
            attempts: 0,
            backoff: Duration::ZERO,
        });
    }

    pub(super) fn start_attempt(&mut self) {
        if let Some(timing) = &mut self.timing {
            timing.attempts += 1;
        }
    }

    pub(super) fn backoff_completed(&mut self, elapsed: Duration) {
        if let Some(timing) = &mut self.timing {
            timing.backoff += elapsed;
        }
    }

    pub(super) fn driver_error(&mut self, error: &Error) {
        let (kind, code) = match error.kind.as_ref() {
            ErrorKind::Command(error) => ("command", Some(error.code)),
            ErrorKind::Write(WriteFailure::WriteError(error)) => ("write", Some(error.code)),
            ErrorKind::Write(WriteFailure::WriteConcernError(error)) => {
                ("write_concern", Some(error.code))
            }
            ErrorKind::Io(_) => ("io", None),
            ErrorKind::ServerSelection { .. } => ("server_selection", None),
            ErrorKind::ConnectionPoolCleared { .. } => ("connection_pool_cleared", None),
            ErrorKind::DnsResolve { .. } => ("dns_resolution", None),
            ErrorKind::Authentication { .. } => ("authentication", None),
            ErrorKind::Transaction { .. } => ("transaction", None),
            ErrorKind::InvalidResponse { .. } => ("invalid_response", None),
            ErrorKind::SessionsNotSupported => ("sessions_not_supported", None),
            ErrorKind::Shutdown => ("shutdown", None),
            _ => ("other", None),
        };
        let (io_kind, os_code) = match error.kind.as_ref() {
            ErrorKind::Io(error) => (Some(error.kind()), error.raw_os_error()),
            _ => (None, None),
        };
        self.last_driver_error = Some(DriverFailure {
            phase: self.phase,
            kind,
            code,
            io_kind,
            os_code,
            transient_transaction: error.contains_label(TRANSIENT_TRANSACTION_ERROR),
            unknown_commit: error.contains_label(mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT),
        });
    }

    pub(super) fn finish(&mut self, outcome: Option<&'static str>) {
        self.finished = true;
        self.emit_timing(outcome.unwrap_or("completed"));
        if let Some(outcome) = outcome {
            self.emit(outcome);
        }
    }

    fn emit_timing(&self, outcome: &'static str) {
        if let Some(timing) = &self.timing {
            let now = Instant::now();
            let operation = if self.batch.is_some() {
                "renew_batch"
            } else {
                "renew"
            };
            let headroom = timing.deadline.saturating_duration_since(now);
            metrics::histogram!(
                "cma_member_renewal_store_headroom_seconds",
                "operation" => operation, "outcome" => outcome
            )
            .record(headroom.as_secs_f64());
            tracing::debug!(
                target: "cma::store::agent_ownership::renewal",
                parent: None,
                operation,
                outcome,
                transaction_attempts = timing.attempts,
                completed_backoff_ms = timing.backoff.as_millis() as u64,
                elapsed_ms = (now - timing.started).as_millis() as u64,
                store_headroom_ms = headroom.as_millis() as u64,
                "Agent ownership renewal timing"
            );
        }
    }

    fn emit(&self, outcome: &'static str) {
        let last = self.last_driver_error.as_ref();
        let batch_owners = self.batch.map(|tokens| {
            tokens
                .iter()
                .map(|token| (agent_hash(token), token.epoch))
                .collect::<Vec<_>>()
        });
        let single = self.batch.is_none().then_some(self.token);
        let single_hash = single.map(agent_hash);
        let message = if self.batch.is_some() {
            "Agent ownership batch renewal failed"
        } else {
            "Agent ownership renewal failed"
        };
        // Driver messages can include endpoint names, document contents or credentials.
        tracing::warn!(
            target: "cma::store::agent_ownership::renewal",
            parent: None,
            agent_sha256 = single_hash.as_ref().map(tracing::field::display),
            instance_sha256 = %format_args!("{:x}", Sha256::digest(&self.token.instance_id)),
            epoch = single.map(|token| token.epoch),
            batch_size = self.batch.map(<[_]>::len),
            batch_owners = batch_owners.as_ref().map(tracing::field::debug),
            phase = self.phase,
            outcome,
            last_driver_phase = last.map(|error| error.phase),
            last_driver_kind = last.map(|error| error.kind),
            last_driver_code = last.and_then(|error| error.code),
            last_driver_io_kind = last.and_then(|error| error.io_kind).map(tracing::field::debug),
            last_driver_os_code = last.and_then(|error| error.os_code),
            last_driver_transient_transaction = last.map(|error| error.transient_transaction),
            last_driver_unknown_commit = last.map(|error| error.unknown_commit),
            "{message}"
        );
    }
}

fn agent_hash(token: &OwnershipToken) -> String {
    format!("{:x}", Sha256::digest(token.agent_id.as_str()))
}

impl Drop for RenewalDiagnostic<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.emit_timing("caller_cancelled");
            self.emit("caller_cancelled");
        }
    }
}

struct DriverFailure {
    phase: &'static str,
    kind: &'static str,
    code: Option<i32>,
    io_kind: Option<std::io::ErrorKind>,
    os_code: Option<i32>,
    transient_transaction: bool,
    unknown_commit: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::{agent_ownership::PROTOCOL_VERSION, AgentId};
    use mongodb::{bson::doc, error::CommandError};
    use std::sync::{Arc, Mutex};

    struct Log(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Log {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn renewal_logs_last_driver_error_without_raw_identifiers_or_message() {
        let output = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer({
                let output = output.clone();
                move || Log(output.clone())
            })
            .finish();
        let token = OwnershipToken {
            agent_id: AgentId("agt-renewal-fixture".into()),
            instance_id: "instance-renewal-fixture".into(),
            epoch: 132,
            protocol: PROTOCOL_VERSION,
        };
        let batch = [
            token.clone(),
            OwnershipToken {
                agent_id: AgentId("agt-other-renewal-fixture".into()),
                epoch: 133,
                ..token.clone()
            },
        ];
        tracing::subscriber::with_default(subscriber, || {
            let error = mongodb::bson::deserialize_from_document::<CommandError>(doc! {
                "code": 112,
                "codeName": "WriteConflict",
                "errmsg": "synthetic driver message excluded from the event",
            })
            .unwrap();
            let error = ErrorKind::Command(error).into();
            {
                let mut diagnostic = RenewalDiagnostic::new(&token);
                diagnostic.phase("fence_member");
                diagnostic.driver_error(&error);
                diagnostic.phase("read_member");
            }
            {
                let mut diagnostic = RenewalDiagnostic::for_batch(&batch);
                diagnostic.phase("fence_member");
                diagnostic.driver_error(&error);
                diagnostic.phase("retry_backoff");
                diagnostic.finish(Some("transaction_deadline"));
            }
            {
                let mut diagnostic = RenewalDiagnostic::for_batch(&batch[..1]);
                diagnostic.phase("commit");
                diagnostic.finish(None);
            }
        });

        let output = output.lock().unwrap();
        let output = std::str::from_utf8(&output).unwrap();
        let mut lines = output.lines();
        let single = lines.next().unwrap();
        assert!(single.contains(&format!("agent_sha256={} ", agent_hash(&token))));
        assert!(single.contains(
            "epoch=132 phase=\"read_member\" outcome=\"caller_cancelled\" last_driver_phase=\"fence_member\" last_driver_kind=\"command\" last_driver_code=112"
        ));
        let batch_event = lines.next().unwrap();
        assert!(batch_event.contains("Agent ownership batch renewal failed"));
        assert!(batch_event.contains(&format!(
            "batch_size=2 batch_owners=[(\"{}\", 132), (\"{}\", 133)]",
            agent_hash(&batch[0]),
            agent_hash(&batch[1]),
        )));
        assert!(batch_event.contains(
            "phase=\"retry_backoff\" outcome=\"transaction_deadline\" last_driver_phase=\"fence_member\" last_driver_kind=\"command\" last_driver_code=112"
        ));
        assert!(lines.next().is_none());
        assert!(!output.contains("synthetic driver message"));
        assert!(!output.contains("agt-renewal-fixture"));
        assert!(!output.contains("agt-other-renewal-fixture"));
        assert!(!output.contains("instance-renewal-fixture"));
    }
}
