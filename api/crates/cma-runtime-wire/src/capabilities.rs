use serde::{Deserialize, Serialize};
pub const RUNTIME_CONTRACT_LABEL: &str = "dev.chrono.cma.runtime-contract";
/// Static abilities proved by a runtime contract.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdapterCapabilities {
    pub conversation: bool,
    pub snapshot: bool,
    pub per_agent_home: bool,
    pub steer: bool,
    pub interrupt: bool,
    pub usage: bool,
    pub resources: bool,
}

pub use crate::runtime_contract::{runtime_contract_label_matches, RuntimeContract};
