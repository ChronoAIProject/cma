//! The work a Guild workspace has for the Agents shared with it.
mod events;

#[cfg(any(test, feature = "test-support"))]
pub use events::InMemoryGuildWorkEventStore;
pub use events::{
    work_event_text, GuildWorkChange, GuildWorkEvent, GuildWorkEventStore,
    GuildWorkEventsUnavailable, MAX_OFFER_CANDIDATES, MAX_WORK_EVENT_TEXT,
};
