use super::{Error, Following, Uuid};
use layer2_core::{
    diagnostic_context::DiagnosticContext,
    sandbox::agent_event_read_diagnostics::{ReadFailure, TARGET},
};
use sha2::{Digest, Sha256};

impl Following {
    // formal: no decision — Record the observed failure and authorization result with the original cursor.
    pub(super) fn trace_read_failure(
        &self,
        trace_id: Uuid,
        failure: ReadFailure,
        error: Error,
        authorized: bool,
    ) {
        tracing::debug!(target: TARGET, parent: None,
            stream_trace_id = %trace_id,
            request_hash = %DiagnosticContext::current().request_hash,
            agent_sha256 = %format_args!("{:x}", Sha256::digest(self.header.id.as_str())),
            after_sequence = self.after,
            phase = failure.phase,
            cause = failure.cause,
            public_code = error.code(),
            error_frame_emitted = authorized,
            "Agent event stream read failed"
        );
    }
}
