use super::{Following, Frame};
use layer2_core::terminal_observation::{self, Details, Outcome, Stage};
use tokio::time::Instant;

impl Following {
    pub(super) fn trace_release(
        &mut self,
        frame: &Frame,
        outcome: Outcome,
        started: Option<Instant>,
    ) {
        let Some((cursor, turn)) = frame.terminal else {
            return;
        };
        let Some(observer) = terminal_observation::active() else {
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
