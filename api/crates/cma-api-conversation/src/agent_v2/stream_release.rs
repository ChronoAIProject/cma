use super::{Following, Frame};
use crate::replay_rules::{
    decide_fragment_release, fragment_release_check, frame_release_check, release_authorized,
    FragmentCheck, FragmentRelease, ReleaseCheck,
};
use layer2_core::terminal_observation::{self, Details, Outcome, Stage};
use tokio::time::Instant;

impl Following {
    // formal: core — Keep the original deadline and authority read before releasing an event. | replay_rules::release_authorized
    pub(super) async fn release(&mut self, frame: &Frame) -> bool {
        let started = frame.terminal.map(|_| Instant::now());
        let expired = self
            .authorization
            .revalidation_deadline()
            .is_some_and(|deadline| deadline <= Instant::now());
        let check = frame_release_check(self.state.event_wake, expired, frame.fragment.is_some());
        if check == ReleaseCheck::Expired {
            self.release_failed = true;
            self.trace_release(frame, Outcome::IdentityChanged, started);
            return false;
        }
        let deadline = self.authorization.read_deadline();
        let recovering = self.durable_recovery;
        if check == ReleaseCheck::Fragment {
            if let Some(released) =
                crate::durable_recovery::read(recovering, deadline, self.release_fragment(frame))
                    .await
            {
                return released;
            }
            self.release_failed = true;
            return false;
        }

        use layer2_core::sandbox::AgentReadError;
        let result = crate::durable_recovery::read(
            recovering,
            deadline,
            self.state.reads.validate_event_stream(&self.authorization),
        )
        .await;
        let outcome = match result {
            Some(Ok(())) => Outcome::Ok,
            Some(Err(AgentReadError::NotFound)) => Outcome::TargetChanged,
            Some(Err(AgentReadError::Forbidden | AgentReadError::Access(_))) => {
                Outcome::IdentityChanged
            }
            None | Some(Err(AgentReadError::Unavailable(_))) => Outcome::Unavailable,
            Some(Err(_)) => Outcome::Aborted,
        };
        self.trace_release(frame, outcome, started);
        self.release_failed = !release_authorized(result);
        !self.release_failed
    }

    // formal: core — Revalidate the original live delivery and defer an invalidated batch for durable catch-up. | replay_rules::decide_fragment_release
    async fn release_fragment(&mut self, frame: &Frame) -> bool {
        // Header reads already check each account's standing.
        let current = match fragment_release_check(
            self.live_batch_needs_validation,
            self.observation.is_some(),
            self.state.event_wake,
        ) {
            FragmentCheck::Standing => {
                let standing = self
                    .state
                    .reads
                    .validate_event_stream_standing(&self.authorization)
                    .await;
                let accepted = release_authorized(Some(standing));
                if !accepted {
                    self.release_failed = true;
                }
                return accepted;
            }
            FragmentCheck::CurrentHeader => {
                self.live_batch_needs_validation = false;
                self.state
                    .reads
                    .current_event_stream_header(&self.authorization)
                    .await
            }
            FragmentCheck::StoredHeader => {
                self.live_batch_needs_validation = false;
                self.state
                    .reads
                    .event_stream_header(&self.authorization)
                    .await
            }
        };
        let Ok(current) = current else {
            self.release_failed = true;
            return false;
        };
        if let FragmentRelease::Defer { catch_up } = decide_fragment_release(
            self.state.event_wake,
            (self.header.runtime_generation, self.header.active_turn),
            (current.runtime_generation, current.active_turn),
        ) {
            // A runtime or turn change can invalidate buffered fragments; newer
            // records cannot, as each fragment's predecessor was delivered. Keep
            // the fragments, catch up durably, then recheck their validity.
            let pending = std::mem::take(&mut self.pending);
            self.header = current;
            self.needs_catchup = catch_up;
            self.deferred_live.push_back(frame.clone());
            self.deferred_live.extend(pending);
            return false;
        }
        true
    }

    // formal: core — Record the original terminal pair only with a current observer. | replay_rules::terminal_trace
    fn trace_release(&mut self, frame: &Frame, outcome: Outcome, started: Option<Instant>) {
        let Some(((cursor, turn), observer)) =
            crate::replay_rules::terminal_trace(frame.terminal, terminal_observation::active())
        else {
            return;
        };
        // A reader or reconnect can release the same durable cursor again.
        let attempt = *self.release_attempt.get_or_insert_with(uuid::Uuid::new_v4);
        observer.record(
            cursor,
            Stage::TerminalReleaseResult,
            Details {
                outcome,
                started,
                turn: Some(turn),
                durable_cursor: Some(cursor),
                release_attempt: Some(attempt),
                wait: self.wait_mode,
                ..Details::default()
            },
        );
    }
}
