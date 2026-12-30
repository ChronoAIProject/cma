use serde::{Deserialize, Serialize};

/// Readers ship before any writer. Once present, provider submissions must name
/// this exact generation before resolving a transport conversation alias.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingGenerationGuard {
    pub generation: u64,
    pub operation_id: String,
}
impl BindingGenerationGuard {
    pub(super) fn valid(&self, generation: u64) -> bool {
        self.generation == generation && valid_operation_id(&self.operation_id)
    }
}

fn valid_operation_id(value: &str) -> bool {
    value.strip_prefix("bprep_").is_some_and(super::reprovision::valid_hash)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationResetFormat {
    V1,
}
