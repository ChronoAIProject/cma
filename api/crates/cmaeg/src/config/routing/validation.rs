use super::{ConfigError, RoutingConfig};

impl RoutingConfig {
    pub(crate) fn validate(&self) -> Result<(), ConfigError> {
        if !self.binding_preparation_enabled && !self.binding_replacement_bindings.is_empty() {
            return Err(ConfigError::Routing(
                "binding replacements require generation-aware preparation".into(),
            ));
        }
        Ok(())
    }
}
