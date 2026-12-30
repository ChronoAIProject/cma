//! Stored Guild work events and their queue contracts.
mod events;
mod question_tool;
mod values_tool;
pub use question_tool::{GuildQuestionCaller, GuildQuestionError, GuildQuestionTool};
pub use values_tool::{
    GuildValueFault, GuildValuesError, GuildValuesTaken, GuildValuesTool, MAX_VALUES_BYTES,
    MAX_VALUE_CHARS, MAX_VALUE_DEPTH,
};

#[cfg(any(test, feature = "test-support"))]
pub use events::InMemoryGuildWorkEventStore;
pub use events::{
    work_event_text, GuildWorkChange, GuildWorkEvent, GuildWorkEventHeld, GuildWorkEventQueue,
    GuildWorkEventStore, GuildWorkEventsUnavailable, EVENT_ACTED_SECONDS, EVENT_CLAIM_SECONDS,
    MAX_OFFER_CANDIDATES, MAX_WORK_EVENT_TEXT,
};
