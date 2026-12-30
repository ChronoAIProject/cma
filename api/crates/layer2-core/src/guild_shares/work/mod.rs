//! Stored Guild work events and their queue contracts.
mod events;
mod question_tool;
pub use question_tool::{GuildQuestionCaller, GuildQuestionError, GuildQuestionTool};

#[cfg(any(test, feature = "test-support"))]
pub use events::InMemoryGuildWorkEventStore;
pub use events::{
    work_event_text, GuildWorkChange, GuildWorkEvent, GuildWorkEventHeld, GuildWorkEventQueue,
    GuildWorkEventStore, GuildWorkEventsUnavailable, EVENT_ACTED_SECONDS, EVENT_CLAIM_SECONDS,
    MAX_OFFER_CANDIDATES, MAX_WORK_EVENT_TEXT,
};
