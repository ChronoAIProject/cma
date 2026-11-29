use layer2_core::agent_ownership::OwnershipToken;
use mongodb::error::{Error, ErrorKind, WriteFailure, TRANSIENT_TRANSACTION_ERROR};
use sha2::{Digest, Sha256};

pub(super) struct RenewalDiagnostic<'a> {
    token: &'a OwnershipToken,
    phase: &'static str,
    last_driver_error: Option<DriverFailure>,
    finished: bool,
}

impl<'a> RenewalDiagnostic<'a> {
    pub(super) fn new(token: &'a OwnershipToken) -> Self {
        Self {
            token,
            phase: "start_session",
            last_driver_error: None,
            finished: false,
        }
    }

    pub(super) fn token(&self) -> &'a OwnershipToken {
        self.token
    }

    pub(super) fn phase(&mut self, phase: &'static str) {
        self.phase = phase;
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
        if let Some(outcome) = outcome {
            self.emit(outcome);
        }
    }

    fn emit(&self, outcome: &'static str) {
        let last = self.last_driver_error.as_ref();
        // Driver messages can include endpoint names, document contents or credentials.
        tracing::warn!(
            target: "cma::store::agent_ownership::renewal",
            parent: None,
            agent_sha256 = %format_args!("{:x}", Sha256::digest(self.token.agent_id.as_str())),
            instance_sha256 = %format_args!("{:x}", Sha256::digest(&self.token.instance_id)),
            epoch = self.token.epoch,
            phase = self.phase,
            outcome,
            last_driver_phase = last.map(|error| error.phase),
            last_driver_kind = last.map(|error| error.kind),
            last_driver_code = last.and_then(|error| error.code),
            last_driver_io_kind = last.and_then(|error| error.io_kind).map(tracing::field::debug),
            last_driver_os_code = last.and_then(|error| error.os_code),
            last_driver_transient_transaction = last.map(|error| error.transient_transaction),
            last_driver_unknown_commit = last.map(|error| error.unknown_commit),
            "Agent ownership renewal failed"
        );
    }
}

impl Drop for RenewalDiagnostic<'_> {
    fn drop(&mut self) {
        if !self.finished {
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
    fn cancelled_renewal_logs_last_driver_error_without_its_message() {
        let output = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer({
                let output = output.clone();
                move || Log(output.clone())
            })
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            let token = OwnershipToken {
                agent_id: AgentId("agt-renewal-fixture".into()),
                instance_id: "instance-renewal-fixture".into(),
                epoch: 132,
                protocol: PROTOCOL_VERSION,
            };
            let error = mongodb::bson::deserialize_from_document::<CommandError>(doc! {
                "code": 112,
                "codeName": "WriteConflict",
                "errmsg": "synthetic driver message excluded from the event",
            })
            .unwrap();
            let mut diagnostic = RenewalDiagnostic::new(&token);
            diagnostic.phase("fence_member");
            diagnostic.driver_error(&ErrorKind::Command(error).into());
            diagnostic.phase("read_member");
        });

        let output = output.lock().unwrap();
        let output = std::str::from_utf8(&output).unwrap();
        assert!(output.contains(
            "epoch=132 phase=\"read_member\" outcome=\"caller_cancelled\" last_driver_phase=\"fence_member\" last_driver_kind=\"command\" last_driver_code=112"
        ));
        assert!(!output.contains("synthetic driver message"));
        assert!(!output.contains("agt-renewal-fixture"));
        assert!(!output.contains("instance-renewal-fixture"));
    }
}
