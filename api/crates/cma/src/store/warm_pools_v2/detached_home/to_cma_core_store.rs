//! Definitions that move to `cma-core-store`.

pub(crate) const DETACHED_AUTHORITY: &str = "warm_pool_v2_detached_authority";

pub(crate) const V2_CLAIM_GUARD: &str = "warm_pool_v2_claim_guard";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2ClaimGuardRecord {
    pub debt_key: String,
    pub claim_key: String,
    pub claim_name: String,
    pub pool_id: String,
    pub op_id: String,
    pub origin_fence: u64,
    pub runtime_generation: u64,
}
