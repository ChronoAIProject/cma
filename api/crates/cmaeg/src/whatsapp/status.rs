pub(crate) use cmaeg_whatsapp::whatsapp::status::{extract, Kind, Status};

#[cfg(test)]
use super::webhook::Error;
#[cfg(test)]
use serde_json::Value;

#[cfg(test)]
#[path = "status_tests.rs"]
mod tests;
