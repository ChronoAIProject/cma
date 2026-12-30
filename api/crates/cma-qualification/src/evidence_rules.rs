//! Qualification evidence must use the selected case and its authorized source.

use crate::scalars::safe_positive;
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("evidence_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_RECEIPT_BYTES: usize = 8_192;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum Source {
    QualificationHook,
    Operator,
    K8sOperator,
}

impl Source {
    /// The schema names the private qualification observer's capture source runner.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result@ == source_rule(self)))]
    pub const fn schema_source(self) -> &'static str {
        match self {
            Self::QualificationHook => "runner",
            Self::Operator => "operator",
            Self::K8sOperator => "k8s_operator",
        }
    }
}


#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == size_rule(bytes)))]
pub fn receipt_size(bytes: usize) -> bool {
    bytes <= MAX_RECEIPT_BYTES
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == authority_rule(epoch, fence, generation)))]
pub fn authority(epoch: u64, fence: Option<u64>, generation: Option<u64>) -> bool {
    if !safe_positive(epoch) {
        return false;
    }
    if let Some(fence) = fence {
        if !safe_positive(fence) {
            return false;
        }
    }
    if let Some(generation) = generation {
        return safe_positive(generation);
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == source_pair_rule(fault, identity, source)))]
pub fn valid_source(fault: bool, identity: bool, source: Source) -> bool {
    fault == identity && fault != matches!(source, Source::QualificationHook)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == row_rule(row@)))]
pub fn known_row(row: &str) -> bool {
    row == "8.1-1A" || row == "8.1-1B"
        || row == "8.1-2" || row == "8.1-3" || row == "8.1-4" || row == "8.1-5"
        || row == "8.1-6" || row == "8.1-7" || row == "8.1-8" || row == "8.1-9"
        || row == "8.2-1" || row == "8.2-2" || row == "8.2-3" || row == "8.2-4"
        || row == "8.3-1" || row == "8.3-2" || row == "8.3-3" || row == "8.3-4" || row == "8.3-5"
}
