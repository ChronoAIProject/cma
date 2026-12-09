pub(super) use cmaeg_whatsapp::whatsapp::shared_facts::extract;

#[cfg(test)]
use super::webhook::{Content, Error};
#[cfg(test)]
use serde_json::Value;

#[cfg(test)]
#[path = "shared_facts_tests.rs"]
pub(crate) mod tests;
