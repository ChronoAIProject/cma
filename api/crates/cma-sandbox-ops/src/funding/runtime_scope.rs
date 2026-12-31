use super::*;

pub struct FundingRuntime<'a> {
    sandbox: &'a Sandbox,
    generation: u64,
}

impl<'a> FundingRuntime<'a> {
    // formal: core — Legacy Sandbox identity qualification and optional attached binding projection select the exact funded runtime | funding_rules::funding_runtime
    pub fn for_state(
        state: &SandboxBillingState,
        sandbox: &'a Sandbox,
    ) -> Result<Option<Self>, FundingError> {
        require_identity(state, sandbox)?;
        let generation = generation(sandbox);
        if !funding_rules::funding_runtime(
            state.runtime_generation,
            generation,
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

    // formal: no decision — Return supplied Sandbox reference
    pub fn sandbox(&self) -> &Sandbox {
        self.sandbox
    }

    // formal: no decision — Return stored generation
    pub fn generation(&self) -> u64 {
        self.generation
    }

    // formal: core — Legacy receipt and runtime identity projection feed the proved subject and generation qualification | funding_rules::receipt_runtime
    pub fn confirmed(self, receipt: &FundingWindow) -> Result<FundedRuntime<'a>, FundingError> {
        if !funding_rules::receipt_runtime(
            funding_rules::funding_subject(
                &receipt.owner_id,
                &receipt.sandbox_id,
                self.sandbox.owner.as_str(),
                self.sandbox.id.as_str(),
            ),
            receipt.runtime_generation,
            self.generation,
        ) {
            return Err(FundingError::Invalid(
                "funding receipt targets another runtime".into(),
            ));
        }
        Ok(FundedRuntime {
            target: self,
            until: receipt.covered_until,
        })
    }
}

pub struct FundedRuntime<'a> {
    target: FundingRuntime<'a>,
    until: u64,
}

impl FundedRuntime<'_> {
    // formal: no decision — Return retained runtime scope
    pub fn target(&self) -> &FundingRuntime<'_> {
        &self.target
    }

    // formal: no decision — Return retained exclusive cutoff
    pub fn until(&self) -> u64 {
        self.until
    }
}

// formal: core — Project current or suspended legacy binding and reservation, map the proved completion decision to fixed outcomes | funding_rules::funding_completion
pub(super) fn completion_state(
    state: &SandboxBillingState,
    sandbox: &Sandbox,
) -> Result<funding_rules::Completion, FundingError> {
    require_identity(state, sandbox)?;
    let binding = sandbox
        .runtime
        .as_ref()
        .or(sandbox.lifecycle.suspended_runtime.as_deref());
    match funding_rules::funding_completion(
        state.runtime_generation,
        binding.map(|binding| binding.provision_generation),
        sandbox.lifecycle.runtime_provision.is_some(),
        generation(sandbox),
    ) {
        observed @ (funding_rules::Completion::Stale | funding_rules::Completion::Current) => {
            Ok(observed)
        }
        funding_rules::Completion::Conflict => Err(FundingError::Conflict),
    }
}

// formal: core — Project exact legacy Sandbox and owner IDs and return fixed identity refusal | funding_rules::funding_subject
pub(super) fn require_identity(
    state: &SandboxBillingState,
    sandbox: &Sandbox,
) -> Result<(), FundingError> {
    if !funding_rules::funding_subject(
        &state.owner_id,
        &state.sandbox_id,
        sandbox.owner.as_str(),
        sandbox.id.as_str(),
    ) {
        return Err(FundingError::Invalid(
            "funding owner or Sandbox changed".into(),
        ));
    }
    Ok(())
}
