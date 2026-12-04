use std::{collections::BTreeMap, fmt, sync::OnceLock};

use serde::{
    de::{self, MapAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    AgentManager,
    EventGateway,
}

impl Scope {
    pub(crate) const fn wire_name(self) -> &'static str {
        match self {
            Self::AgentManager => "agent_manager",
            Self::EventGateway => "event_gateway",
        }
    }

    /// Agent Manager owns the entire registry. Event Gateway receives only its values.
    pub fn includes(self, key: RuntimeSwitchKey) -> bool {
        self == Self::AgentManager || key.spec().owner == self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailurePolicy {
    HoldLastValid,
    DenyNewWhenStale,
}

impl FailurePolicy {
    const fn wire_name(self) -> &'static str {
        match self {
            Self::HoldLastValid => "hold_last_valid",
            Self::DenyNewWhenStale => "deny_new_when_stale",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwitchSpec {
    pub name: &'static str,
    pub owner: Scope,
    pub default: bool,
    pub failure: FailurePolicy,
    pub description: &'static str,
}

macro_rules! switches {
    ($($key:ident => ($wire:literal, $owner:ident, $default:literal, $failure:ident, $description:literal)),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        pub enum RuntimeSwitchKey {
            $(#[serde(rename = $wire)] $key),+,
            #[serde(rename = "CMAEG_CONTEXT_RETRY_ENABLED")]
            RetiredContextRetry,
        }
        impl RuntimeSwitchKey {
            pub const ALL: [Self; 12] = [$(Self::$key),+];

            pub const fn spec(self) -> SwitchSpec {
                match self {
                    $(Self::$key => SwitchSpec {
                        name: $wire, owner: Scope::$owner, default: $default,
                        failure: FailurePolicy::$failure, description: $description,
                    }),+,
                    Self::RetiredContextRetry => SwitchSpec {
                        name: "CMAEG_CONTEXT_RETRY_ENABLED", owner: Scope::EventGateway,
                        default: false, failure: FailurePolicy::HoldLastValid,
                        description: "Retained snapshot compatibility only.",
                    },
                }
            }
        }
    };
}

switches! {
    ActivityReadSampling => ("CHRONO_ACTIVITY_OPERATIONAL_READ_SAMPLING_ENABLED", AgentManager, false, HoldLastValid, "Sample successful operational reads."),
    AgentFileReadTimings => ("CHRONO_AGENT_FILE_READ_TIMINGS_ENABLED", AgentManager, false, HoldLastValid, "Measure Agent file reads."),
    ManagerContextDiagnostics => ("CHRONO_CMAEG_CONTEXT_DIAGNOSTICS_ENABLED", AgentManager, false, HoldLastValid, "Record Agent Manager context diagnostics."),
    ObservationOpenTrace => ("CHRONO_OBSERVATION_OPEN_TRACE_ENABLED", AgentManager, false, HoldLastValid, "Trace observation startup."),
    ReadFrameBudget => ("CHRONO_READ_FRAME_BUDGET_ENABLED", AgentManager, false, HoldLastValid, "Apply bounded read frame admission."),
    SandboxAgentProjection => ("CHRONO_SANDBOX_AGENT_PROJECTION_ENABLED", AgentManager, false, HoldLastValid, "Read Sandbox Agent detail through the projection."),
    SandboxBindingHoldMetrics => ("CHRONO_SANDBOX_BINDING_HOLD_METRICS_ENABLED", AgentManager, false, HoldLastValid, "Report Sandbox binding hold metrics."),
    SandboxDetailEnrichmentConcurrent => ("CHRONO_SANDBOX_DETAIL_ENRICHMENT_CONCURRENT_ENABLED", AgentManager, false, HoldLastValid, "Run independent Sandbox detail reads concurrently."),
    SandboxDetailTimings => ("CHRONO_SANDBOX_DETAIL_TIMINGS_ENABLED", AgentManager, true, HoldLastValid, "Measure Sandbox detail phases."),
    SilentSignIn => ("CHRONO_SILENT_SIGN_IN_ENABLED", AgentManager, false, HoldLastValid, "Offer silent sign-in when permitted."),
    GatewayContextDiagnostics => ("CMAEG_CONTEXT_DIAGNOSTICS_ENABLED", EventGateway, false, HoldLastValid, "Record Event Gateway context diagnostics."),
    OutboundMessages => ("CMAEG_OUTBOUND_MESSAGES_WRITES_ENABLED", EventGateway, true, DenyNewWhenStale, "Admit new outbound messages."),
}

pub struct RegistryV1;

impl RegistryV1 {
    pub const VERSION: u16 = 1;

    pub fn keys(scope: Scope) -> impl Iterator<Item = RuntimeSwitchKey> {
        RuntimeSwitchKey::ALL
            .into_iter()
            .filter(move |key| scope.includes(*key))
    }

    pub fn defaults(scope: Scope) -> SwitchValues {
        Self::keys(scope)
            .map(|key| (key, key.spec().default))
            .collect()
    }

    pub fn defaults_hash() -> &'static str {
        static HASH: OnceLock<String> = OnceLock::new();
        HASH.get_or_init(|| {
            let mut hash = Sha256::new();
            hash.update(b"cma-runtime-switch-registry-v1\n");
            for key in RuntimeSwitchKey::ALL {
                let spec = key.spec();
                hash.update(format!(
                    "{}\t{}\t{}\t{}\n",
                    spec.name,
                    spec.owner.wire_name(),
                    spec.default,
                    spec.failure.wire_name()
                ));
            }
            format!("{:x}", hash.finalize())
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct SwitchValues(BTreeMap<RuntimeSwitchKey, bool>);

impl SwitchValues {
    pub fn get(&self, key: RuntimeSwitchKey) -> Option<bool> {
        self.0.get(&key).copied()
    }

    pub fn iter(&self) -> impl Iterator<Item = (RuntimeSwitchKey, bool)> + '_ {
        self.0.iter().map(|(&key, &value)| (key, value))
    }

    pub fn insert(&mut self, key: RuntimeSwitchKey, value: bool) {
        self.0.insert(key, value);
    }

    pub fn remove(&mut self, key: RuntimeSwitchKey) {
        self.0.remove(&key);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn require_complete(&self, scope: Scope) -> Result<(), ContractError> {
        if self.0.keys().copied().eq(RegistryV1::keys(scope)) {
            Ok(())
        } else {
            Err(ContractError::InvalidScope)
        }
    }
}

impl FromIterator<(RuntimeSwitchKey, bool)> for SwitchValues {
    fn from_iter<T: IntoIterator<Item = (RuntimeSwitchKey, bool)>>(iter: T) -> Self {
        Self(iter.into_iter().collect())
    }
}

impl<'de> Deserialize<'de> for SwitchValues {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ValuesVisitor;
        impl<'de> Visitor<'de> for ValuesVisitor {
            type Value = SwitchValues;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an object of distinct registered boolean switches")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<SwitchValues, A::Error> {
                let mut values = BTreeMap::new();
                while let Some((key, value)) = input.next_entry::<RuntimeSwitchKey, bool>()? {
                    if values.insert(key, value).is_some() {
                        return Err(de::Error::custom("duplicate switch"));
                    }
                }
                Ok(SwitchValues(values))
            }
        }
        deserializer.deserialize_map(ValuesVisitor)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ContractError {
    #[error("unsupported snapshot version or registry")]
    Incompatible,
    #[error("snapshot has an invalid service scope or key set")]
    InvalidScope,
    #[error("snapshot digest does not match its contents")]
    DigestMismatch,
    #[error("snapshot epoch differs from the bound epoch")]
    EpochMismatch,
    #[error("snapshot revision is older than the installed revision")]
    OlderRevision,
    #[error("snapshot contents differ at the same revision")]
    RevisionMismatch,
    #[error("snapshot cannot replace environment policy")]
    Environment,
}

impl RuntimeSwitchKey {
    pub fn active(self) -> bool {
        self != Self::RetiredContextRetry
    }
}
impl Ord for RuntimeSwitchKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.spec().name.cmp(other.spec().name)
    }
}
impl PartialOrd for RuntimeSwitchKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
