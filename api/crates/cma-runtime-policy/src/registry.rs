use std::{collections::BTreeMap, fmt, sync::OnceLock};

use serde::{
    de::{self, MapAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use sha2::{Digest, Sha256};

use crate::rules;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

const _: () = assert!(Scope::AgentManager as isize == 0 && Scope::EventGateway as isize == 1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Scope {
    AgentManager,
    EventGateway,
}

impl Scope {
    // formal: core — Pass the original typed value to the canonical tag rule. | registry::scope_tag
    pub(crate) fn wire_name(self) -> &'static str {
        scope_tag(self)
    }

    /// Agent Manager owns the entire registry. Event Gateway receives only its values.
    // formal: blocked — Check scope using the actual catalog owner selected for the key. | catalog mapping | The generated catalog and the Serde key mapping are outside the typed scope proof. | registry_wire_names_match_the_catalog
    pub fn includes(self, key: RuntimeSwitchKey) -> bool {
        rules::scope_includes(self as isize, key.spec().owner as isize)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FailurePolicy {
    HoldLastValid,
    DenyNewWhenStale,
}

impl FailurePolicy {
    // formal: core — Pass the original typed value to the canonical tag rule. | registry::failure_tag
    fn wire_name(self) -> &'static str {
        failure_tag(self)
    }
}

impl Serialize for FailurePolicy {
    // formal: blocked — Preserve the typed policy's Serde unit variant. | Serde dispatch | The generic serializer has no resolved body in the inventory. | registry_wire_names_match_the_catalog
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let index = matches!(self, Self::DenyNewWhenStale) as u32;
        serializer.serialize_unit_variant("FailurePolicy", index, self.wire_name())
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

            // formal: blocked — Return the fixed metadata row for the selected key. | registry table | The macro expands the catalog and Serde labels together. | registry_wire_names_match_the_catalog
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

// Connect the proved ordinal rule to the one retained catalog variant.
const _: () = assert!(RuntimeSwitchKey::RetiredContextRetry as isize == rules::RETIRED_RETRY_KEY);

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

    // formal: blocked — Select the ordered keys for the scope. | iterator filter | The iterator invokes scope validation through a closure and the typed call analysis does not follow that edge. | registry_membership_and_retired_visibility
    pub fn keys(scope: Scope) -> impl Iterator<Item = RuntimeSwitchKey> {
        RuntimeSwitchKey::ALL
            .into_iter()
            .filter(move |key| scope.includes(*key))
    }

    // formal: blocked — Build the scoped catalog with each included key’s default. | iterator collection | The catalog selection runs inside filter and map callbacks. | registry_membership_and_retired_visibility
    pub fn defaults(scope: Scope) -> SwitchValues {
        Self::keys(scope)
            .map(|key| (key, key.spec().default))
            .collect()
    }

    // formal: blocked — The registry hash input order and field framing are inside the OnceLock and formatting wrapper. | snapshot_digests_preserve_registry_scope_and_retained_values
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
    // formal: blocked — Forward the key to the map and copy its original optional Boolean. | map dispatch | The standard map lookup and copy are external to the crate. | registry_membership_and_retired_visibility
    pub fn get(&self, key: RuntimeSwitchKey) -> Option<bool> {
        self.0.get(&key).copied()
    }

    // formal: blocked — Expose ordered map entries, copying the stored key and Boolean. | map dispatch | The standard ordered iterator and its callback are external to the call inventory. | registry_membership_and_retired_visibility
    pub fn iter(&self) -> impl Iterator<Item = (RuntimeSwitchKey, bool)> + '_ {
        self.0.iter().map(|(&key, &value)| (key, value))
    }

    // formal: blocked — Forward the supplied key and Boolean unchanged to the map. | map dispatch | The standard map update has no resolved call body in the inventory. | registry_membership_and_retired_visibility
    pub fn insert(&mut self, key: RuntimeSwitchKey, value: bool) {
        self.0.insert(key, value);
    }

    // formal: blocked — Forward the supplied key unchanged to the map. | map dispatch | The standard map removal has no resolved call body in the inventory. | registry_membership_and_retired_visibility
    pub fn remove(&mut self, key: RuntimeSwitchKey) {
        self.0.remove(&key);
    }

    // formal: blocked — Expose whether the wrapped map has any entries. | map dispatch | The standard map query has no resolved call body in the inventory. | registry_membership_and_retired_visibility
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    // formal: core — Require the exact current key set without the retained key. | rules::valid_key_set
    pub fn require_complete(&self, scope: Scope) -> Result<(), ContractError> {
        self.check_keys(scope, false)
    }

    // formal: core — Compare ordered active keys and check retry presence against the registry generation. | rules::valid_key_set
    pub(super) fn check_keys(&self, scope: Scope, retained: bool) -> Result<(), ContractError> {
        let retry = RuntimeSwitchKey::RetiredContextRetry;
        let has_retry = self.0.contains_key(&retry);
        let active = self.0.keys().copied().filter(|key| key.active());
        if rules::valid_key_set(retained, has_retry, active.eq(RegistryV1::keys(scope))) {
            Ok(())
        } else {
            Err(ContractError::InvalidScope)
        }
    }
}

impl FromIterator<(RuntimeSwitchKey, bool)> for SwitchValues {
    // formal: blocked — Carry the input pairs into the wrapped map with its standard collection semantics. | map dispatch | Generic collection dispatch supplies the last-value-wins behaviour. | registry_membership_and_retired_visibility
    fn from_iter<T: IntoIterator<Item = (RuntimeSwitchKey, bool)>>(iter: T) -> Self {
        Self(iter.into_iter().collect())
    }
}

impl<'de> Deserialize<'de> for SwitchValues {
    // formal: blocked — Decode a map with the checked duplicate-key visitor. | Serde dispatch | The deserializer dispatches the visitor through a generic library call. | registry_membership_and_retired_visibility
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ValuesVisitor;
        impl<'de> Visitor<'de> for ValuesVisitor {
            type Value = SwitchValues;

            // formal: blocked — Write the fixed switch-map syntax description. | formatting call | The formatter’s write dispatch is opaque to the typed inventory. | registry_membership_and_retired_visibility
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an object of distinct registered boolean switches")
            }

            // formal: core — Refuse the first duplicate key after decoding each complete entry. | rules::accepts_switch_entry
            fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<SwitchValues, A::Error> {
                let mut values = BTreeMap::new();
                while let Some((key, value)) = input.next_entry::<RuntimeSwitchKey, bool>()? {
                    if !rules::accepts_switch_entry(values.insert(key, value)) {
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
    // formal: core — Exclude the retained retry key from live reads. | rules::active_switch
    pub fn active(self) -> bool {
        rules::active_switch(self as isize)
    }
}
impl Ord for RuntimeSwitchKey {
    // formal: blocked — Compare the two catalog names in argument order. | catalog mapping | The generated catalog still lacks contracts for the name bindings. | registry_membership_and_retired_visibility
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        rules::compare_key_names(self.spec().name.as_bytes(), other.spec().name.as_bytes())
    }
}
impl PartialOrd for RuntimeSwitchKey {
    // formal: blocked — Wrap the total catalog-name ordering in Some. | trait dispatch | The inventory cannot follow the standard Ord call to the local implementation. | registry_membership_and_retired_visibility
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

// Rule — Write the canonical tag for the typed scope.
#[cfg_attr(verus_keep_ghost, verus_spec(tag => ensures crate::proofs::typed_scope_tag(value, tag)))]
pub fn scope_tag(value: Scope) -> &'static str {
    let consumer = matches!(value, Scope::EventGateway);
    rules::scope_wire_name(consumer as isize)
}

// Rule — Write the canonical tag for the typed failure.
#[cfg_attr(verus_keep_ghost, verus_spec(tag => ensures crate::proofs::typed_failure_tag(value, tag)))]
pub fn failure_tag(value: FailurePolicy) -> &'static str {
    let deny = matches!(value, FailurePolicy::DenyNewWhenStale);
    rules::failure_wire_name(deny as isize)
}
