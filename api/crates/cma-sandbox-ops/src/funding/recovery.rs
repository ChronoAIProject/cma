use super::*;

impl ProviderFundingAdapter {
    // formal: blocked — Async duplicate receipt lookup and CAS of the whole retained window after exact receipt validation | funding_ports::failed_or_uncertain_adoption_never_sends_unconfirmed_state_and_restart_is_idempotent
    pub(super) async fn adopt_pending(
        &self,
        state: &mut SandboxBillingState,
        request: &ReserveRequest,
        receipt: FundingWindow,
    ) -> Result<(), FundingError> {
        if !funding_rules::new_receipt(
            state.pending.as_ref() == Some(request),
            state
                .current
                .as_ref()
                .is_some_and(|current| current.window_id == receipt.window_id),
            state.windows.iter().any(|retained| {
                retained.window.request_id == receipt.request_id
                    || retained.window.window_id == receipt.window_id
            }),
        ) {
            return Err(FundingError::Invalid(
                "pending receipt is not a new retained window".into(),
            ));
        }
        validate_receipt(request, &receipt, state.current.as_ref())?;
        let mut next = state.clone();
        next.coverage_start = funding_rules::coverage_start(
            next.current
                .as_ref()
                .map(|previous| previous.runtime_generation),
            receipt.runtime_generation,
            next.coverage_start,
            receipt.covered_from,
        );
        next.current = Some(receipt.clone());
        next.windows.push(RetainedWindow {
            window: receipt,
            evidence: None,
        });
        next.pending = None;
        next.attempts = 0;
        next.last_error = None;
        self.state.save(&mut next).await?;
        *state = next;
        Ok(())
    }

    // formal: blocked — Async missing Sandbox evidence send and recovery lookup only, with retained pending request validation and bounded retry | funding_ports::purged_sandbox_recovers_committed_pending_receipt_without_new_admission
    pub(super) async fn reconcile_missing(
        &self,
        mut state: SandboxBillingState,
        now: SystemTime,
    ) -> Result<(), FundingError> {
        state.stopped = true;
        state.retained_disk_gib = 0;
        state.retry_at = seconds(now).saturating_add(60);
        state.last_error = unresolved(&state);
        self.state.save(&mut state).await?;

        // Previously frozen windows can progress even when pending lookup is unavailable.
        if let Err(error) = self.emit_evidence(&mut state, seconds(now)).await {
            if let FundingError::RateLimited(delay) = error {
                self.extend_missing_retry(&state, now, delay).await?;
                return Err(FundingError::RateLimited(delay));
            }
            return Err(error);
        }
        if let Some(request) = checked_pending(&state)?.cloned() {
            let receipt = match self.provider.recover(&request.request_id).await {
                Ok(Some(receipt)) => receipt,
                result => {
                    let error = result.err().unwrap_or(FundingError::NotFound);
                    if let FundingError::RateLimited(delay) = &error {
                        state.retry_at = funding_rules::missing_retry(seconds(now), *delay);
                    }
                    state.attempts = state.attempts.saturating_add(1);
                    state.last_error = Some(error.to_string());
                    self.state.save(&mut state).await?;
                    return Err(error);
                }
            };
            self.adopt_pending(&mut state, &request, receipt).await?;
        }
        state.last_error = unresolved(&state);
        self.state.save(&mut state).await
    }

    // formal: blocked — Async reread and revision fence; keep later retry date using the proved signed timestamp bound | funding_ports::missing_evidence_rate_limit_extends_only_the_current_revision
    async fn extend_missing_retry(
        &self,
        observed: &SandboxBillingState,
        now: SystemTime,
        delay: u64,
    ) -> Result<(), FundingError> {
        let mut durable = self
            .state
            .load(&SandboxId(observed.sandbox_id.clone()))
            .await?
            .ok_or(FundingError::Conflict)?;
        durable.retry_at = funding_rules::missing_retry_extension(
            observed.revision,
            durable.revision,
            durable.retry_at,
            funding_rules::missing_retry(seconds(now), delay),
        )
        .ok_or(FundingError::Conflict)?;
        self.state.save(&mut durable).await
    }
}

// formal: core — Project pending and retained-window facts and allocate the fixed unresolved diagnostic | funding_rules::missing_unresolved
fn unresolved(state: &SandboxBillingState) -> Option<String> {
    funding_rules::missing_unresolved(state.windows.len(), state.pending.is_some())
        .then(|| "purged Sandbox has unresolved funding or retained evidence".into())
}

// formal: core — Project the exact durable pending request, quote and predecessor identity into the proved missing-recovery qualification | funding_rules::pending_authority
fn checked_pending(state: &SandboxBillingState) -> Result<Option<&ReserveRequest>, FundingError> {
    let Some(request) = &state.pending else {
        return Ok(None);
    };
    if !funding_rules::pending_authority(
        funding_rules::PendingIdentity {
            owner: &request.owner_id,
            sandbox: &request.sandbox_id,
            generation: request.runtime_generation,
            operation: &request.operation_id,
            request: &request.request_id,
            quote: &request.quote_id,
            previous: request.previous_window_id.as_deref(),
        },
        funding_rules::PendingAuthority {
            owner: &state.owner_id,
            sandbox: &state.sandbox_id,
            generation: state.runtime_generation,
            operation: &state.operation_id,
            predecessor: state
                .current
                .as_ref()
                .map(|window| funding_rules::PredecessorIdentity {
                    owner: &window.owner_id,
                    sandbox: &window.sandbox_id,
                    generation: window.runtime_generation,
                    request: &window.request_id,
                    window: &window.window_id,
                }),
            quote: state
                .quote
                .as_ref()
                .map(|quote| funding_rules::QuoteIdentity {
                    owner: &quote.owner_id,
                    sandbox: &quote.sandbox_id,
                    quote: &quote.quote_id,
                }),
        },
    ) {
        return Err(FundingError::Invalid(
            "pending funding identity differs from retained state".into(),
        ));
    }
    Ok(Some(request))
}
