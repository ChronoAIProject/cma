use std::collections::BTreeMap;

use cma_trigger::nyxid::catalog::CATALOG_PATH;

use super::{
    decode, malformed, Deserialize, NyxidServiceConnectionBroker, ServiceConnectionError,
    ServiceId, SubjectId,
};

pub(super) mod requestable;

#[cfg(test)]
#[path = "catalog_tests.rs"]
mod tests;
