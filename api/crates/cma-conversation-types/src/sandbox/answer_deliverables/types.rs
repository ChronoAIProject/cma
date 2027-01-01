#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use serde::{Deserialize, Serialize};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum DeliverableResource {
    AgentArtifact { id: String },
    Document { id: String, revision: u64 },
    LiveFile { path: String },
}
