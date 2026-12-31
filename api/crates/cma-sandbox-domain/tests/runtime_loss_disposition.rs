use cma_sandbox_domain::runtime_loss_disposition::{
    runtime_loss_disposition, RuntimeLossDisposition::*,
};
use cma_sandbox_domain::status::AgentStatus::{Ready, Starting, Stopping};

#[test]
fn runtime_loss_preserves_pending_custody_before_pausing() {
    assert_eq!(
        runtime_loss_disposition(true, Starting, false, false),
        PreservePending
    );
    assert_eq!(
        runtime_loss_disposition(true, Stopping, false, true),
        PreservePending
    );
    assert_eq!(
        runtime_loss_disposition(true, Ready, true, true),
        PreservePending
    );
    assert_eq!(
        runtime_loss_disposition(true, Ready, false, true),
        PauseConversation
    );
    assert_eq!(runtime_loss_disposition(true, Ready, false, false), Stop);
    assert_eq!(runtime_loss_disposition(false, Starting, true, true), Stop);
}
