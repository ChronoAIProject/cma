use serde::{Deserialize, Serialize};

mod receipts;
pub mod validation;

pub use receipts::{
    HomeDeleteReceipt, HomeFinalityReceipt, HomeProvisionReceipt,
};

/// This receipt makes no claim about a CSI backing volume or physical disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HomeCleanupScope {
    NamespacedClaim,
}
