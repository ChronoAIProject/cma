//! Preserve the existing Layer 3 receipt types over the original published Home attachment.

use cma_sandbox_contract::home_finality as contract;

use crate::agent_sandbox::NativePoolHomeOrigin;

pub use contract::HomeCleanupScope;

pub type HomeProvisionReceipt = contract::HomeProvisionReceipt<NativePoolHomeOrigin>;
pub type HomeDeleteReceipt = contract::HomeDeleteReceipt<NativePoolHomeOrigin>;
pub type HomeFinalityReceipt = contract::HomeFinalityReceipt<NativePoolHomeOrigin>;
