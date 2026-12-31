//! Exact Sandbox selectors for operator-only staging qualification.

use layer2_core::SandboxId;

const DROP_OPEN_REPLY: &str = "CHRONO_STAGING_DROP_ACP_OPEN_REPLY_FOR_SANDBOX";
const PARK_RUNTIME_UPDATE: &str = "CHRONO_STAGING_PARK_RUNTIME_UPDATE_FOR_SANDBOX";
const LOG_RECOVERY_REFUSAL: &str = "CHRONO_STAGING_LOG_RECOVERY_REFUSAL_FOR_SANDBOX";

#[derive(Clone, PartialEq, Eq)]
pub struct StagingSandboxControls {
    pub open_reply_loss: Option<String>,
    pub park_runtime_update: Option<SandboxId>,
    pub log_recovery_refusal: Option<SandboxId>,
}

impl StagingSandboxControls {
    // formal: blocked — Read the three effectful selectors in order and construct the typed Sandbox IDs. | process_config_boundary::staging_settings_keep_the_exact_environment_and_id_order
    pub fn from_lookup(
        lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    ) -> Result<Self, String> {
        Ok(Self {
            open_reply_loss: sandbox_from_lookup(lookup, DROP_OPEN_REPLY)?,
            park_runtime_update: sandbox_from_lookup(lookup, PARK_RUNTIME_UPDATE)?.map(SandboxId),
            log_recovery_refusal: sandbox_from_lookup(lookup, LOG_RECOVERY_REFUSAL)?.map(SandboxId),
        })
    }
}

// formal: blocked — Look up the optional setting and environment, then apply the two proved comparisons. | process_config_boundary::staging_settings_keep_the_exact_environment_and_id_order
fn sandbox_from_lookup(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    setting: &str,
) -> Result<Option<String>, String> {
    let Some(sandbox_id) = lookup(setting)? else {
        return Ok(None);
    };
    if !crate::process_config_decision::staging_environment(
        lookup("CHRONO_ENVIRONMENT")?.as_deref(),
    ) {
        return Ok(None);
    }
    if !crate::startup_gate_decision::canonical_canary_id(sandbox_id.as_bytes()) {
        return Err(format!("{setting} must specify one exact Sandbox ID"));
    }
    Ok(Some(sandbox_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = "sbx_00000000000000000000000000000001";
    fn load(
        setting: &str,
        environment: Option<&str>,
        switch: Option<&str>,
    ) -> Result<Option<SandboxId>, String> {
        StagingSandboxControls::from_lookup(&mut |key| {
            Ok(match key {
                key if key == setting => switch,
                LOG_RECOVERY_REFUSAL | DROP_OPEN_REPLY | PARK_RUNTIME_UPDATE => None,
                "CHRONO_ENVIRONMENT" => environment,
                _ => panic!("unexpected key {key}"),
            }
            .map(str::to_owned))
        })
        .map(|controls| {
            assert!(controls.open_reply_loss.is_none());
            if setting == PARK_RUNTIME_UPDATE {
                assert!(controls.log_recovery_refusal.is_none());
                controls.park_runtime_update
            } else {
                assert!(controls.park_runtime_update.is_none());
                controls.log_recovery_refusal
            }
        })
    }

    #[test]
    fn sandbox_selector_defaults_off_and_requires_staging() {
        for setting in [PARK_RUNTIME_UPDATE, LOG_RECOVERY_REFUSAL] {
            assert_eq!(load(setting, Some("staging"), None).unwrap(), None);
            for environment in [
                None,
                Some("production"),
                Some("development"),
                Some("Staging"),
            ] {
                assert_eq!(load(setting, environment, Some(FIXTURE)).unwrap(), None);
            }
            assert_eq!(
                load(setting, Some("staging"), Some(FIXTURE)).unwrap(),
                Some(SandboxId(FIXTURE.into()))
            );
        }
    }

    #[test]
    fn sandbox_selector_rejects_empty_wildcard_and_multiple_targets() {
        for setting in [PARK_RUNTIME_UPDATE, LOG_RECOVERY_REFUSAL] {
            for value in ["", "*", "sbx_*", &format!("{FIXTURE},{FIXTURE}")] {
                assert!(load(setting, Some("staging"), Some(value)).is_err());
            }
        }
    }

    #[test]
    fn staging_controls_select_their_own_sandboxes() {
        let other = "sbx_00000000000000000000000000000002";
        let diagnostic = "sbx_00000000000000000000000000000003";
        let controls = StagingSandboxControls::from_lookup(&mut |key| {
            Ok(Some(
                match key {
                    DROP_OPEN_REPLY => other,
                    PARK_RUNTIME_UPDATE => FIXTURE,
                    LOG_RECOVERY_REFUSAL => diagnostic,
                    "CHRONO_ENVIRONMENT" => "staging",
                    _ => panic!("unexpected key {key}"),
                }
                .into(),
            ))
        })
        .unwrap();
        assert_eq!(controls.open_reply_loss.as_deref(), Some(other));
        assert_eq!(
            controls.park_runtime_update,
            Some(SandboxId(FIXTURE.into()))
        );
        assert_eq!(
            controls.log_recovery_refusal,
            Some(SandboxId(diagnostic.into()))
        );
    }
}
