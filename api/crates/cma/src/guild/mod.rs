//! What this service and Guild say to each other: Guild's addresses,
//! headers, signatures and event format are known here and nowhere else.
mod events;
mod intake;
mod signature;

pub(crate) use intake::GuildEventIntake;
pub(crate) use signature::{keys as signing_keys_in, Key as SigningKey};
