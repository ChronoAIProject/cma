//! Static, managed Flow assets and explicit prepare/status/commit authority.
pub(crate) mod callback;
pub(crate) mod commit;
pub(crate) mod management;
pub(crate) mod provision;
pub(crate) mod registry;
pub(crate) mod service;
#[cfg(test)]
pub(crate) mod test_fixture;
#[cfg(test)]
mod tests;
pub(crate) mod worker;

pub(crate) use cmaeg_whatsapp::whatsapp::forms::{
    compile, hash, unique_json, values, Error, JSON_VERSION, MAX_JSON_BYTES, MAX_SUBMITTED_BYTES,
    SCREEN,
};

#[cfg(test)]
mod management_tests;

#[cfg(test)]
pub(crate) mod durable_tests;

#[cfg(test)]
mod recovery_reads_tests;

#[cfg(test)]
pub(crate) mod suppression_fixture;
#[cfg(test)]
mod suppression_legacy_worker_tests;
#[cfg(test)]
mod suppression_outcomes_tests;
#[cfg(test)]
mod suppression_races_gate_tests;
#[cfg(test)]
mod suppression_recovery_tests;
#[cfg(test)]
mod suppression_tests;
#[cfg(test)]
mod tests_commit;
#[cfg(test)]
mod tests_recovery;
