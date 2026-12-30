//! The work a Guild workspace has for the Agents shared with it, what the
//! workspace is told of those shares, and the work a share holds from it.
mod desk;
mod intake;
mod launches;
mod listing;
mod registrar;
mod registration;
mod roster;
mod runner;
mod runs;
mod task;
mod task_parts;
mod turns;
mod turns_rows;
mod waits;

pub use desk::{
    GuildEndAnswer, GuildEnding, GuildKeepAnswer, GuildOpenWork, GuildQuestionReply, GuildScreen,
    GuildTakeAnswer, GuildTakeRefusal, GuildWorkDesk,
};

use layer2_core::guild_shares::work as events;
#[cfg(test)]
pub use layer2_core::guild_shares::work::InMemoryGuildWorkEventStore;
pub use layer2_core::guild_shares::work::{
    work_event_text, GuildWorkChange, GuildWorkEvent, GuildWorkEventHeld, GuildWorkEventQueue,
    GuildWorkEventStore, GuildWorkEventsUnavailable, EVENT_ACTED_SECONDS, EVENT_CLAIM_SECONDS,
    MAX_OFFER_CANDIDATES, MAX_WORK_EVENT_TEXT,
};

pub use intake::{GuildIntakeRound, GuildWorkIntake, GuildWorkTaker};
pub use launches::GuildWorkLaunches;
pub use layer2_core::guild_shares::work::{
    GuildQuestionCaller, GuildQuestionError, GuildQuestionTool,
};
pub use listing::{
    GuildAvailability, GuildDirectory, GuildListing, GuildListingAnswer, GuildListingNames,
    GuildListingRefusal, GuildRecognition, GuildStanding, GuildWithdrawalAnswer, ScreenedNames,
    StoredTitles, MAX_LISTING_NAME_CHARS,
};
pub use registrar::{GuildRegistrar, GuildRegistrationRound};
#[cfg(test)]
pub use registration::InMemoryGuildRegistrationStore;
pub use registration::{
    GuildRegistration, GuildRegistrationStep, GuildRegistrationStore, GuildTold, CLAIM_SECONDS,
    REFRESH_SECONDS, WITHDRAWAL_KEPT_SECONDS,
};
pub use roster::{
    cool_seconds, GuildListed, GuildRoster, COOL_SECONDS, LONGEST_COOL_SECONDS,
    SWEEP_CLAIM_SECONDS, SWEEP_SECONDS,
};
pub use runner::{GuildOffered, GuildRunRound, GuildRunner};
#[cfg(test)]
pub use runs::InMemoryGuildRunStore;
pub use runs::{
    GuildQuestion, GuildQuestionState, GuildRun, GuildRunChange, GuildRunEnd, GuildRunEnding,
    GuildRunHold, GuildRunOpening, GuildRunPhase, GuildRunStore, GuildTokens, HOLD_SECONDS,
    KEEP_SECONDS, RUN_CLAIM_SECONDS, RUN_KEPT_SECONDS,
};
pub use task::{
    answer_kept, GuildAttempt, GuildRelatedWork, GuildReplied, GuildResource, GuildTask,
    GuildTaskReply, MAX_ANSWER_CHARS,
};
pub use turns::{GuildTurnAnswer, GuildTurnLeft, GuildTurns, StoredTurns};
#[cfg(test)]
pub use waits::InMemoryGuildWaitStore;
pub use waits::{
    GuildAccessAsked, GuildAccessRequests, GuildAccessStanding, GuildAccessWaits,
    GuildResumeAnswer, GuildWait, GuildWaitOpening, GuildWaitStore, ACCESS_WAIT_SECONDS,
    MAX_WAITED_REQUESTS, WAIT_CLAIM_SECONDS, WAIT_KEPT_SECONDS,
};
