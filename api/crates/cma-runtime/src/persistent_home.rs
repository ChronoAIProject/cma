//! Durable authority and installation evidence for a mounted Sandbox home.

use cma_runtime::admission::home_binding_valid;
use cma_runtime::enforcement::{self, GenerationReclaim, InstallationEvidence};
use cma_runtime::home_binding::{
    initial_binding_matches, plan_home_binding, HomeBindingIdentity, HomeBindingObservation,
    HomeBindingStep,
};
use cma_runtime::persistent_home_rules::{
    fresh_home_binding, home_generation_matches, FreshHomeBinding, HomeBindingRecord,
};
use cma_runtime_wire::runtime_status::RuntimeStatusRequest;
use serde::{Deserialize, Serialize};

use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::install_state::InstallRecord;

#[path = "persistent_home_io.rs"]
mod io;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binding {
    version: u8,
    sandbox_id: String,
    home_identity: String,
    runtime_generation: u64,
    restore: Option<RestoreMarker>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RestoreMarker {
    request_sha256: String,
    completed: bool,
}

impl Binding {
    // formal: decision-free — Borrow the four exact identity fields into the comparison record.
    fn identity(&self) -> HomeBindingIdentity<'_> {
        (
            self.version,
            &self.sandbox_id,
            &self.home_identity,
            self.runtime_generation,
        )
    }

    // formal: no decision — Borrow the decoded binding fields for the exact retry comparison.
    fn retry_record(&self) -> HomeBindingRecord<'_> {
        HomeBindingRecord {
            version: self.version,
            sandbox: self.sandbox_id.as_bytes(),
            home: self.home_identity.as_bytes(),
            generation: self.runtime_generation,
            restore: self
                .restore
                .as_ref()
                .map(|marker| (marker.request_sha256.as_bytes(), marker.completed)),
        }
    }

    // formal: no decision — Validate the decoded inventory and discard only the accepted value.
    pub(crate) fn validate_inventory(bytes: &[u8], config: &RuntimeConfig) -> Result<()> {
        Self::decode_inventory(bytes, config).map(|_| ())
    }

    // formal: core — Require the exact inventory generation after decoding and validating the binding. | persistent_home_rules::home_generation_matches
    pub(crate) fn decode_inventory(bytes: &[u8], config: &RuntimeConfig) -> Result<Self> {
        let binding: Self =
            serde_json::from_slice(bytes).map_err(|_| invalid("home binding is malformed"))?;
        binding.validate(config)?;
        if !home_generation_matches(binding.runtime_generation, config.generation) {
            return Err(invalid(
                "home binding generation does not match the inventory",
            ));
        }
        Ok(binding)
    }

    // formal: core — Convert the validated wire identity into a fresh binding with no restore authority. | persistent_home_rules::fresh_home_binding
    fn new(config: &RuntimeConfig) -> Result<Self> {
        let request = RuntimeStatusRequest {
            sandbox_id: config.sandbox_id.clone(),
            generation: config.generation,
            home_identity: config
                .home_identity
                .clone()
                .ok_or_else(|| invalid("home identity is absent"))?,
        };
        request
            .validate()
            .map_err(|_| invalid("home identity is invalid"))?;
        let FreshHomeBinding {
            version,
            sandbox,
            home,
            generation,
            restore,
        } = fresh_home_binding(
            request.sandbox_id,
            request.home_identity,
            request.generation,
        );
        Ok(Self {
            version,
            sandbox_id: sandbox,
            home_identity: home,
            runtime_generation: generation,
            restore,
        })
    }

    // formal: blocked — Project the Serde home binding and validated runtime wire identity into the checked binding rule. | home_binding_contract
    fn validate(&self, config: &RuntimeConfig) -> Result<()> {
        let expected = Self::new(config)?;
        if !home_binding_valid(
            (
                self.version,
                self.sandbox_id.as_bytes(),
                self.home_identity.as_bytes(),
            ),
            (
                expected.version,
                expected.sandbox_id.as_bytes(),
                expected.home_identity.as_bytes(),
            ),
            self.runtime_generation,
            self.restore
                .as_ref()
                .map(|restore| restore.request_sha256.as_bytes()),
        ) {
            return Err(invalid(
                "persistent home belongs to another identity or has invalid state",
            ));
        }
        Ok(())
    }

    // formal: blocked — Project Serde install variants and restore markers into the checked installation authority rule. | installation_authority_contract
    pub(crate) fn installation_ready(&self, record: Option<&InstallRecord>) -> Result<bool> {
        let evidence = match record {
            Some(InstallRecord::Completed { .. }) => InstallationEvidence::Completed,
            Some(InstallRecord::Inherited { receipt, .. }) => {
                InstallationEvidence::Inherited(receipt.restore_request_sha256.as_bytes())
            }
            _ => InstallationEvidence::Other,
        };
        let restore = self
            .restore
            .as_ref()
            .map(|marker| (marker.request_sha256.as_bytes(), marker.completed));
        enforcement::installation_authority(evidence, restore)
            .map_err(|()| invalid("home restore marker disagrees with installation authority"))
    }
}

// formal: blocked — std::fs and serde_json read and persist the binding in the order chosen by home_binding::plan_home_binding and generation_reclaim. | home_binding_plan_contract
pub(crate) fn initialize(config: &RuntimeConfig) -> Result<Option<Binding>> {
    let mut step = plan_home_binding(HomeBindingObservation::Configuration {
        bound: config.home_identity.is_some(),
    });
    let mut binding = loop {
        step = match step {
            HomeBindingStep::Unbound => return Ok(None),
            HomeBindingStep::ReadBinding => {
                plan_home_binding(HomeBindingObservation::Binding(io::read(config)?))
            }
            HomeBindingStep::Reuse(binding) => break binding,
            HomeBindingStep::InspectInstallation => {
                plan_home_binding(HomeBindingObservation::Installation {
                    present: crate::install_state::inspect(config)?.is_some(),
                })
            }
            HomeBindingStep::InspectDirectory => {
                plan_home_binding(HomeBindingObservation::Directory {
                    uninitialized: io::uninitialized(config)?,
                })
            }
            HomeBindingStep::Create => {
                let binding = Binding::new(config)?;
                io::publish(config, &binding, true)?;
                break binding;
            }
            HomeBindingStep::Refuse => {
                return Err(invalid(
                    "an existing runtime home has no durable ownership binding",
                ));
            }
        };
    };
    binding.validate(config)?;
    match enforcement::generation_reclaim(config.generation, binding.runtime_generation) {
        GenerationReclaim::Refuse => {
            return Err(invalid(
                "an older runtime generation cannot reclaim this home",
            ))
        }
        GenerationReclaim::Keep => {}
        GenerationReclaim::Advance => {
            // Advance authority before journal recovery or credential delivery.
            binding.runtime_generation = config.generation;
            io::publish(config, &binding, false)?;
        }
    }
    io::clean_temporary(config)?;
    Ok(Some(binding))
}

// formal: core — Require the observed persistent home binding to belong to this generation. | persistent_home_rules::home_generation_matches
pub(crate) fn verify(config: &RuntimeConfig) -> Result<Option<Binding>> {
    if config.home_identity.is_none() {
        return Ok(None);
    }
    if !crate::paths::path_is_directory(&config.home) {
        return Err(invalid("persistent home directory is missing or replaced"));
    }
    let binding = io::read(config)?.ok_or_else(|| invalid("persistent home binding is missing"))?;
    binding.validate(config)?;
    if !home_generation_matches(binding.runtime_generation, config.generation) {
        return Err(invalid(
            "this runtime generation no longer owns the persistent home",
        ));
    }
    Ok(Some(binding))
}

/// Initial publication recovery must never reuse restored or advanced authority.
// formal: blocked — std::fs and serde_json read the binding before home_binding::initial_binding_matches and initial_home_generation. | initial_binding_identity_contract
pub(crate) fn verify_initial(config: &RuntimeConfig) -> Result<()> {
    if !enforcement::initial_home_generation(config.generation) {
        return Err(invalid("home is not an initial un-restored binding"));
    }
    let observed = verify(config)?;
    let expected = Binding::new(config)?;
    if !initial_binding_matches(
        observed
            .as_ref()
            .map(|binding| (binding.identity(), binding.restore.is_some())),
        expected.identity(),
    ) {
        return Err(invalid("home is not an initial un-restored binding"));
    }
    Ok(())
}

// formal: no decision — Return the existing persistent home refusal with the supplied detail.
fn invalid(detail: &str) -> RuntimeError {
    RuntimeError::rejected("persistent_home_invalid", detail)
}
