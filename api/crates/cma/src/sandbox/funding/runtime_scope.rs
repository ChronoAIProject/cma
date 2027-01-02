use super::*;
use cma_operation_runner::fenced_timeout::provision_funding_identity_rules::{
    provision_funding_owner, provision_funding_runtime, provision_funding_runtime_receipt,
    FundingRuntimeIdentity,
};

pub(crate) struct FundingRuntime<'a> {
    sandbox: &'a Sandbox,
    generation: u64,
}

impl<'a> FundingRuntime<'a> {
    // formal: blocked — Qualify the original billing state and its bound runtime. | Concrete Sandbox and billing state | provision_funding_runtime selects the exact generation and the historical optional binding. | sandbox::funding::tests::runtime_controls::prospective_generation_never_authorizes_deadline_on_an_old_bound_runtime
    pub(super) fn for_state(
        state: &SandboxBillingState,
        sandbox: &'a Sandbox,
    ) -> Result<Option<Self>, FundingError> {
        require_identity(state, sandbox)?;
        let generation = generation(sandbox);
        if !provision_funding_runtime(
            generation,
            state.runtime_generation,
            sandbox
                .runtime
                .as_ref()
                .map(|binding| binding.provision_generation),
            sandbox.lifecycle.runtime_provision.is_some(),
        ) {
            return Ok(None);
        }
        Ok(Some(Self {
            sandbox,
            generation,
        }))
    }

    pub(super) fn sandbox(&self) -> &Sandbox {
        self.sandbox
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    // formal: blocked — Carry the original qualified runtime and provider cutoff. | Concrete billing window | provision_funding_runtime_receipt checks the exact owner, Sandbox and generation before releasing the original cutoff. | sandbox::funding::tests::runtime_controls::funded_cutoff_requires_exact_receipt_owner_sandbox_and_generation
    pub(super) fn confirmed(
        self,
        receipt: &FundingWindow,
    ) -> Result<FundedRuntime<'a>, FundingError> {
        let until = provision_funding_runtime_receipt(
            FundingRuntimeIdentity {
                sandbox: self.sandbox.id.as_str(),
                owner: self.sandbox.owner.as_str(),
                generation: self.generation,
            },
            FundingRuntimeIdentity {
                sandbox: &receipt.sandbox_id,
                owner: &receipt.owner_id,
                generation: receipt.runtime_generation,
            },
            receipt.covered_until,
        )
        .ok_or_else(|| FundingError::Invalid("funding receipt targets another runtime".into()))?;
        Ok(FundedRuntime {
            target: self,
            until,
        })
    }
}

pub(crate) struct FundedRuntime<'a> {
    target: FundingRuntime<'a>,
    until: u64,
}

impl FundedRuntime<'_> {
    pub(super) fn target(&self) -> &FundingRuntime<'_> {
        &self.target
    }

    pub(super) fn until(&self) -> u64 {
        self.until
    }
}

pub(super) fn completion_applies(
    state: &SandboxBillingState,
    sandbox: &Sandbox,
) -> Result<bool, FundingError> {
    require_identity(state, sandbox)?;
    let binding = sandbox
        .runtime
        .as_ref()
        .or(sandbox.lifecycle.suspended_runtime.as_deref());
    let completed = match binding.and_then(|binding| binding.provision_generation) {
        Some(generation) => generation,
        None if binding.is_some() && sandbox.lifecycle.runtime_provision.is_some() => {
            return Err(FundingError::Conflict);
        }
        None => generation(sandbox),
    };
    match completed.cmp(&state.runtime_generation) {
        std::cmp::Ordering::Less => Ok(false),
        std::cmp::Ordering::Equal => Ok(true),
        std::cmp::Ordering::Greater => Err(FundingError::Conflict),
    }
}

pub(super) fn require_identity(
    state: &SandboxBillingState,
    sandbox: &Sandbox,
) -> Result<(), FundingError> {
    if !provision_funding_owner(
        (&state.owner_id, sandbox.owner.as_str()),
        (&state.sandbox_id, sandbox.id.as_str()),
    ) {
        return Err(FundingError::Invalid(
            "funding owner or Sandbox changed".into(),
        ));
    }
    Ok(())
}
