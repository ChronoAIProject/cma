//! Order the effects for one row in the sealed retirement sweep.

use std::future::Future;

use super::retire_sandbox_rules::{RetireSandboxPlan, RetireSandboxTarget};

/// Existing retirement store effects on a discovered parent.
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

// formal: blocked — MongoDB transactions run through the async port. retire_sandbox_plan selects the original target and whether the operator seal must succeed before publication. | fenced_timeout::retire_sandbox::retirement_seals_before_publication_with_the_discovered_writer
pub async fn execute_retire_sandbox<P: RetireSandboxPort>(
    port: &P,
    plan: RetireSandboxPlan<'_, P::Sandbox, P::Owner>,
) -> Result<P::Publication, P::Error> {
    let target = match plan {
        RetireSandboxPlan::SealThenPublish(target) => {
            port.seal(&target).await?;
            target
        }
        RetireSandboxPlan::Publish(target) => target,
    };
    port.publish(&target).await
}
