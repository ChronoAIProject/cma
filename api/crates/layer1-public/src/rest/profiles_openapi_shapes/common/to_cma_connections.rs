//! Definitions that move to `cma-connections`.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct SandboxProfileReference {
    pub id: String,
    pub revision: u32,
}
