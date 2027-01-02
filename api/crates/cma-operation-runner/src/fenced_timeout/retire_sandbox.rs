//! Execute the store calls for one discovered retirement.

use std::future::Future;

use cma_sandbox_domain::lease::ActiveOpLease;

use super::retire_sandbox_rules::{
    retirement_action, RetireSandboxTarget, RetirementAction, RetirementObservation,
};

/// The existing retirement effects, bound to the caller's store.
pub trait RetireSandboxPort: Sync {
    type Sandbox: Sync;
    type Owner: Sync;
    type Publication: Send;
    type Error: Send;

    fn seal(
        &self,
        target: &RetireSandboxTarget<'_, Self::Sandbox, Self::Owner>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    fn publish(
        &self,
        target: &RetireSandboxTarget<'_, Self::Sandbox, Self::Owner>,
    ) -> impl Future<Output = Result<Self::Publication, Self::Error>> + Send;
}

// formal: blocked — Execute only the next store call selected from discovery or the last seal result. | Async store calls | The rule carries the exact target through a successful seal and returns the original failure on refusal. | fenced_timeout::retire_sandbox_rules::retirement_action | fenced_timeout::retire_sandbox::retirement_seals_before_publication_with_the_discovered_writer
pub async fn execute_retire_sandbox<P: RetireSandboxPort>(
    port: &P,
    sandbox: &P::Sandbox,
    owner: &P::Owner,
    lease: &ActiveOpLease,
    needs_operator_seal: bool,
) -> Result<P::Publication, P::Error> {
    let mut observed = RetirementObservation::Discovered {
        sandbox,
        owner,
        lease,
        needs_operator_seal,
    };
    loop {
        observed = match retirement_action(observed) {
            RetirementAction::Seal(target) => {
                let result = port.seal(&target).await;
                RetirementObservation::SealReturned { target, result }
            }
            RetirementAction::Publish(target) => return port.publish(&target).await,
            RetirementAction::Refused(error) => return Err(error),
        };
    }
}
