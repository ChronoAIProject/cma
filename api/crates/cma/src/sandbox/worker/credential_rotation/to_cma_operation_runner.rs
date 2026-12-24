//! Definitions that move to `cma-operation-runner`.

use super::*;

/// E5 confirms the selected member at this exact, running receiver.
pub(crate) struct CredentialReceiverProof {
    pub(crate) runtime: RuntimeIdentity,
    pub(crate) owner_epoch: u64,
    /// The acknowledged Sandbox owner the rotation presents. The runtime admits
    /// a Sandbox-owned rotation only from the owner it acknowledged.
    pub(crate) receiver: ConfirmedSandboxReceiver,
}
