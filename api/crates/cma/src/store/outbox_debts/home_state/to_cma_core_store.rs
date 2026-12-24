//! Definitions that move to `cma-core-store`.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HomeTarget {
    pub allocation_id: String,
    pub allocation_uid: String,
    pub home: layer3_adapter::HomeVolumeRequest,
    pub receipt: Option<layer3_adapter::HomeVolumeReceipt>,
}
