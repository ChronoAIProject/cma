//! What this service and Guild say to each other: Guild's addresses,
//! headers, signatures and event format are known here and nowhere else.
mod directory;
mod events;
mod intake;
mod screen;
mod signature;
mod task;

pub(crate) use directory::GuildAgentDirectory;
#[cfg(test)]
pub(crate) use directory::{local_guild, ListingGuild, WorkingGuild};
pub(crate) use intake::GuildEventIntake;
pub(crate) use screen::GuildAnswerScreen;
#[cfg(test)]
pub(crate) use screen::TestScanner;
pub(crate) use signature::{keys as signing_keys_in, Key as SigningKey};
