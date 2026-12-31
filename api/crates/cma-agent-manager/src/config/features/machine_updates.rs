use layer2_core::SandboxId;
use uuid::Uuid;

use crate::startup_gate_decision::{
    canonical_canary_id, machine_canary_matches, machine_update_includes, machine_update_label,
    machine_update_mode, MachineUpdateMode,
};

const SETTING: &str = "CHRONO_MANAGED_MACHINE_RUNTIME_UPDATES";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ManagedMachineUpdates {
    #[default]
    Disabled,
    Canary(Uuid),
    All,
}

impl ManagedMachineUpdates {
    // formal: core — Read the mode and construct the matching variant with the parsed UUID when selected. | startup_gate_decision::machine_update_mode
    pub(super) fn read(
        lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    ) -> Result<Self, String> {
        let raw = lookup(SETTING)?;
        let raw = raw.as_deref();
        let canary = raw.and_then(sandbox_uuid);
        let mode = machine_update_mode(raw, canary.is_some());
        let selected = match mode {
            Some(MachineUpdateMode::Disabled) => Some(Self::Disabled),
            Some(MachineUpdateMode::All) => Some(Self::All),
            Some(MachineUpdateMode::Canary) => canary.map(Self::Canary),
            None => None,
        };
        selected.ok_or_else(|| format!("{SETTING} requires disabled, all, or a Sandbox ID"))
    }

    // formal: core — Project the UUID-bearing rollout variant to its proved reporting label. | startup_gate_decision::machine_update_label
    pub fn mode(self) -> &'static str {
        let mode = match self {
            Self::Disabled => MachineUpdateMode::Disabled,
            Self::Canary(_) => MachineUpdateMode::Canary,
            Self::All => MachineUpdateMode::All,
        };
        machine_update_label(mode)
    }

    // formal: core — Apply the proved mode and exact matching UUID to the Sandbox rollout check. | startup_gate_decision::machine_update_includes
    pub fn includes(self, id: &SandboxId) -> bool {
        match self {
            Self::Disabled => machine_update_includes(MachineUpdateMode::Disabled, false),
            Self::Canary(expected) => machine_update_includes(
                MachineUpdateMode::Canary,
                machine_canary_matches(
                    sandbox_uuid(id.as_str()).map(|requested| requested.as_u128()),
                    expected.as_u128(),
                ),
            ),
            Self::All => machine_update_includes(MachineUpdateMode::All, false),
        }
    }
}

// formal: core — Validate the exact Sandbox ID before decoding the UUID suffix. | startup_gate_decision::canonical_canary_id
fn sandbox_uuid(value: &str) -> Option<Uuid> {
    if !canonical_canary_id(value.as_bytes()) {
        return None;
    }
    Uuid::parse_str(&value[4..]).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_and_canary_scope_fail_closed() {
        let allowed = SandboxId::generate();
        let other = SandboxId::generate();
        for value in [None, Some("disabled".to_owned())] {
            let disabled = ManagedMachineUpdates::read(&mut |_| Ok(value.clone())).unwrap();
            assert_eq!(disabled.mode(), "disabled");
            assert!(!disabled.includes(&allowed));
        }
        let all = ManagedMachineUpdates::read(&mut |_| Ok(Some("all".into()))).unwrap();
        assert_eq!(all.mode(), "all");
        assert!(all.includes(&other));
        let canary = ManagedMachineUpdates::read(&mut |_| Ok(Some(allowed.to_string()))).unwrap();
        assert_eq!(canary.mode(), "canary");
        assert!(canary.includes(&allowed));
        assert!(!canary.includes(&other));
        assert!(ManagedMachineUpdates::read(&mut |_| Ok(Some("true".into()))).is_err());
    }
}
