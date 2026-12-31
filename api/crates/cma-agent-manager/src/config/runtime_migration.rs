//! Operator-owned policy and evidence publication paths; no request-supplied files.
use layer2_core::sandbox::RuntimeMigrationPolicy;
use std::{fs::File, io::Read, path::PathBuf};

use crate::{
    domain_config_decision::nonempty_setting,
    feature_validation::strict_switch,
    migration_selection::{migration_publication_refusal, rebind_migration_sources},
    scalar_config_decision::{policy_bytes_within_limit, POLICY_MAX_BYTES},
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeMigrationConfig {
    pub enabled: bool,
    pub policy: Option<RuntimeMigrationPolicy>,
    pub bundle_path: Option<PathBuf>,
}

impl RuntimeMigrationConfig {
    // formal: core — Read the bounded policy, rebind its sources and enforce the proved publication requirements. | migration_selection::migration_publication_refusal
    pub fn from_lookup(
        lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    ) -> Result<Self, String> {
        let enabled = strict_switch(
            lookup("CHRONO_RUNTIME_MIGRATION_ENABLED")?.as_deref(),
            false,
        )
        .ok_or("CHRONO_RUNTIME_MIGRATION_ENABLED must be true or false")?;
        let policy_setting = lookup("CHRONO_RUNTIME_MIGRATION_POLICY_FILE")?;
        let path = nonempty_setting(policy_setting.as_deref());
        let bundle_setting = lookup("CHRONO_RUNTIME_MIGRATION_BUNDLE_FILE")?;
        let bundle_path = nonempty_setting(bundle_setting.as_deref()).map(PathBuf::from);
        let policy = path
            .map(|path| {
                let mut bytes = Vec::new();
                File::open(path)
                    .map_err(|_| "runtime migration policy unavailable")?
                    .take(POLICY_MAX_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| "runtime migration policy unreadable")?;
                if !policy_bytes_within_limit(bytes.len()) {
                    return Err("runtime migration policy exceeds bound");
                }
                let mut policy: RuntimeMigrationPolicy = serde_json::from_slice(&bytes)
                    .map_err(|_| "runtime migration policy malformed")?;
                // Every restart begins a new local source incarnation and baseline.
                // This is server binding at startup, never renewal of supplied proof.
                policy.qualified_sources = rebind_migration_sources(
                    &policy.qualified_sources,
                    layer2_core::sandbox::runtime_desktop_process_incarnation(),
                    |source, incarnation| {
                        let mut source = source.clone();
                        source.process_incarnation = incarnation.to_owned();
                        (source.process_incarnation.clone(), source)
                    },
                    |source| source.validate().is_ok(),
                )
                .ok_or("runtime migration source unsupported")?;
                policy
                    .validate()
                    .map_err(|_| "runtime migration policy invalid")?;
                Ok::<_, &str>(policy)
            })
            .transpose()
            .map_err(str::to_owned)?;
        if let Some(reason) =
            migration_publication_refusal(enabled, policy.is_some(), bundle_path.is_some())
        {
            return Err(reason.into());
        }
        Ok(Self {
            enabled,
            policy,
            bundle_path,
        })
    }
}
