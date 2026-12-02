use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Environment, EnvironmentDefaults, Scope};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RollbackClass {
    RestoreInput,
    PreserveDurableState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AcceptanceSpec {
    pub name: &'static str,
    pub owner: Scope,
    pub startup_default: bool,
    pub qualified_defaults: EnvironmentDefaults,
    pub rollback: RollbackClass,
}

macro_rules! keys {
    ($($key:ident => ($name:literal, $owner:ident, $rollback:ident)),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        pub enum AcceptanceKey {
            $(#[serde(rename = $name)] $key),+
        }

        impl AcceptanceKey {
            pub const ALL: [Self; 9] = [$(Self::$key),+];

            pub const fn spec(self) -> AcceptanceSpec {
                match self {
                    $(Self::$key => AcceptanceSpec {
                        name: $name,
                        owner: Scope::$owner,
                        startup_default: false,
                        qualified_defaults: EnvironmentDefaults { staging: true },
                        rollback: RollbackClass::$rollback,
                    }),+
                }
            }
        }
    };
}

keys! {
    IncrementalText => ("CHRONO_AGENT_INCREMENTAL_TEXT_ENABLED", AgentManager, PreserveDurableState),
    InputReceiptReadOnly => ("CHRONO_RESPONSE_INPUT_RECEIPT_READ_ONLY_ENABLED", AgentManager, PreserveDurableState),
    ToolExitCodes => ("CHRONO_TASK_EXPERIENCE_POLICY.capabilities.tool_exit_codes", AgentManager, PreserveDurableState),
    ActivityHistoryCapture => ("CMAEG_ACTIVITY_HISTORY_CAPTURE", EventGateway, PreserveDurableState),
    ActivityHistoryRead => ("CMAEG_ACTIVITY_HISTORY_ENABLED", EventGateway, RestoreInput),
    ChannelUpdateReceipts => ("CMAEG_CHANNEL_UPDATE_RECEIPTS_ENABLED", EventGateway, PreserveDurableState),
    ExternalOutcomeObservation => ("CMAEG_EXTERNAL_OUTCOME_OBSERVATION_ENABLED", EventGateway, RestoreInput),
    RecoveryPacing => ("CMAEG_LEGACY_ROUTED_RECOVERY_PACING_ENABLED", EventGateway, RestoreInput),
    PreparationAcknowledgement => ("CMAEG_ROUTED_PREPARATION_ACKNOWLEDGEMENT_ENABLED", EventGateway, PreserveDurableState),
}

pub struct AcceptanceRegistry;

impl AcceptanceRegistry {
    pub const VERSION: u16 = 2;
    pub const PROFILE_ID: &'static str = "acceptance-v2";

    pub fn keys(scope: Scope) -> impl Iterator<Item = AcceptanceKey> {
        AcceptanceKey::ALL
            .into_iter()
            .filter(move |key| scope == Scope::AgentManager || key.spec().owner == scope)
    }

    /// The digest identifies the full profile, including when only the Gateway
    /// subset is projected. Adoption and rollout qualifications are separate.
    pub fn defaults_digest(environment: Environment) -> Option<String> {
        let environment_name = environment_name(environment)?;
        let mut hash = Sha256::new();
        hash.update(b"cma-runtime-switch-defaults-v2\n");
        hash.update(format!("{}\t{}\n", Self::PROFILE_ID, environment_name));
        for key in AcceptanceKey::ALL {
            let spec = key.spec();
            let environment_default = qualified_default(key, environment);
            hash.update(format!(
                "{}\t{}\t{}\t{}\n",
                spec.name,
                spec.owner.wire_name(),
                spec.startup_default,
                environment_default.map_or("-", |value| if value { "true" } else { "false" }),
            ));
        }
        Some(format!("{:x}", hash.finalize()))
    }
}

pub(super) const fn environment_name(environment: Environment) -> Option<&'static str> {
    match environment {
        Environment::Development => Some("development"),
        Environment::Staging => Some("staging"),
        Environment::Production => Some("production"),
        Environment::Unknown => None,
    }
}

pub(super) const fn qualified_default(
    key: AcceptanceKey,
    environment: Environment,
) -> Option<bool> {
    match environment {
        Environment::Staging => Some(key.spec().qualified_defaults.staging),
        Environment::Production => Some(false),
        Environment::Development | Environment::Unknown => None,
    }
}
