mod decimal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_process_identity_spec.rs");

/// The first process uses the original Agent-lifetime operation IDs. Each
/// subsequent process pairs its Open and Close under one incarnation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentProcessAction {
    Open,
    Close,
}

impl AgentProcessAction {
    // Rule — Preserve the complete slot text and append the selected action and delimiters.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures process_prefix_rule(self, agent, result@)))]
    pub fn prefix(self, agent: &str) -> String {
        let mut prefix = "agent:".to_owned();
        prefix.push_str(agent);
        prefix.push_str(":");
        prefix.push_str(match self {
            Self::Open => "open",
            Self::Close => "close",
        });
        prefix.push_str(":");
        prefix
    }

    // Rule — Use the original spelling at one and the canonical unsigned decimal spelling otherwise.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures process_operation_id_rule(self, agent, incarnation, result@)))]
    pub fn operation_id(self, agent: &str, incarnation: u64) -> String {
        let mut prefix = self.prefix(agent);
        if incarnation == 1 {
            prefix.push_str("v1");
        } else {
            prefix.push_str(&decimal::decimal_text(incarnation));
            prefix.push_str(":v1");
        }
        prefix
    }

    // Rule — Recognize only the original first or a canonical successor for the exact slot and action within the wire size limit.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == process_incarnation_rule(self, agent, operation_id)))]
    pub fn incarnation(self, agent: &str, operation_id: &str) -> Option<u64> {
        if operation_id.as_bytes().len() > 256 {
            return None;
        }
        let prefix = self.prefix(agent);
        decimal::parse_process_id(prefix.as_str().as_bytes(), operation_id.as_bytes())
    }
}

/// Format an unsigned value as canonical ASCII decimal, including zero and one.
pub use decimal::decimal_text as unsigned_decimal_text;

/// Parse a canonical decimal successor greater than one, within the unsigned range.
pub use decimal::parse_decimal;
