use super::{ConfigError, RoutingConfig, CMAEG_ROUTED_RECOVERY_ENABLED};

impl RoutingConfig {
    pub(crate) fn validate(&self) -> Result<(), ConfigError> {
        if !self.recovery_enabled
            && (self.custom_durable_execution_enabled
                || self.admission_enabled
                || self.preparation_acknowledgement_enabled
                || self.legacy_recovery_pacing_enabled
                || self.provider_start_measurement_enabled
                || self.external_outcome_observation_enabled
                || self.quoted_context_enabled
                || self.media_continuations_enabled
                || self.accepted_answer_receipts_enabled
                || self.binding_preparation_enabled
                || !self.execution_records.is_empty())
        {
            return Err(ConfigError::Routing(format!(
                "{CMAEG_ROUTED_RECOVERY_ENABLED} must be enabled before selecting records or admitting routed events"
            )));
        }
        if !self.binding_preparation_enabled && !self.binding_replacement_bindings.is_empty() {
            return Err(ConfigError::Routing(
                "binding replacements require generation-aware preparation".into(),
            ));
        }
        Ok(())
    }
}
