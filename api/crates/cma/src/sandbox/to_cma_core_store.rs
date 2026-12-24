//! Definitions that move to `cma-core-store`.

#[cfg_attr(test, derive(Clone))]
pub(crate) enum RollbackHome {
    Observed(Box<layer3_adapter::HomeVolumeReceipt>),
    Outstanding,
}
