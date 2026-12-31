//! Persist the funding decision before a lifecycle effect or reservation.
use super::*;

impl ProviderFundingAdapter {
    // formal: blocked — Async provider recover before identical reserve replay and fenced adoption | funding_ports::absent_receipt_replays_exact_request_and_transport_failure_does_not
    pub(super) async fn recover_pending(
        &self,
        state: &mut SandboxBillingState,
    ) -> Result<(), FundingError> {
        let Some(request) = state.pending.clone() else {
            return Ok(());
        };
        // A 404 is not proof of non-commit: reserve replays the identical durable payload.
        let receipt = match self.provider.recover(&request.request_id).await? {
            Some(receipt) => receipt,
            None => self.provider.reserve(request.clone()).await?,
        };
        self.adopt_pending(state, &request, receipt).await
    }

    // formal: blocked — Recover pending first and apply funding_reset, funding_observed_advance, funding_observed_current and funding_observed_quote around the fenced saves and provider calls | funding_ports::reserve_is_durable_idempotent_and_renews_only_at_boundary
    pub(super) async fn fund(
        &self,
        sandbox: &Sandbox,
        state: &mut SandboxBillingState,
        allocation: Allocation,
        now: u64,
    ) -> Result<(), FundingError> {
        // Finish any ambiguous mutation before deciding whether to create another one.
        self.recover_pending(state).await?;
        let target_generation = generation(sandbox);
        if let Some(no_funded_history) = funding_rules::funding_reset(
            state.unbilled_generation,
            state.current.is_some(),
            state.pending.is_some(),
            state.windows.len(),
        ) {
            // A later lifecycle may enroll prospectively after an excluded generation.
            debug_assert!(no_funded_history);
            state.start_generation(sandbox, target_generation);
            state.unbilled_generation = None;
            state.stopped = false;
            state.quote = None;
            self.state.save(state).await?;
        }
        match funding_rules::funding_observed_advance(
            state.runtime_generation,
            target_generation,
            state.current.as_ref().map(|window| window.covered_until),
            now,
            state.windows.len(),
        ) {
            funding_rules::GenerationAdvance::Current => {}
            funding_rules::GenerationAdvance::Overflow => {
                return Err(FundingError::Invalid("generation overflow".into()));
            }
            funding_rules::GenerationAdvance::NonConsecutive => {
                return Err(FundingError::Invalid(
                    "NyxID requires the next consecutive funded runtime generation".into(),
                ));
            }
            funding_rules::GenerationAdvance::Retained => {
                return Err(FundingError::Retryable(
                    "prior coverage and retained evidence must finish before replacement".into(),
                ));
            }
            funding_rules::GenerationAdvance::Advance => {
                state.start_generation(sandbox, target_generation);
                state.quote = None;
                state.stopped = false;
                self.state.save(state).await?;
            }
        }
        let coverage = funding_rules::funding_observed_current(
            target_generation,
            (
                allocation.cpu_millis,
                allocation.memory_mib,
                allocation.disk_gib,
            ),
            state
                .current
                .as_ref()
                .map(|window| funding_rules::CurrentFundingWindow {
                    generation: window.runtime_generation,
                    until: window.covered_until,
                    capacity: (
                        window.allocation.cpu_millis,
                        window.allocation.memory_mib,
                        window.allocation.disk_gib,
                    ),
                }),
            now,
        );
        match coverage {
            Some(funding_rules::CurrentCoverage::AllocationExceeded) => {
                return Err(FundingError::Unfunded("confirmed window does not cover the requested allocation; a new generation is required".into()));
            }
            Some(funding_rules::CurrentCoverage::Expired) => {
                return Err(FundingError::Unfunded(
                    "coverage expired; a new authorized runtime generation is required".into(),
                ));
            }
            Some(funding_rules::CurrentCoverage::Sufficient) => return Ok(()),
            Some(funding_rules::CurrentCoverage::Renew) | None => {}
        }
        if funding_rules::evidence_backlog(state.windows.len()) {
            return Err(FundingError::Retryable(
                "retained evidence backlog prevents new coverage".into(),
            ));
        }
        // A quote persisted before a crash is not current cohort authority.
        // Until any reservation may exist, recheck money-free admission first.
        if funding_rules::requote(state.quote.is_some(), state.current.is_some()) {
            let maximum = maximum_allocation(sandbox);
            let quote = match self
                .provider
                .quote(QuoteRequest {
                    owner_id: state.owner_id.clone(),
                    sandbox_id: state.sandbox_id.clone(),
                    allocation: maximum.clone(),
                })
                .await
            {
                Ok(quote) => quote,
                Err(FundingError::NotEnrolled)
                    if funding_rules::unbilled_admission(
                        state.current.is_some(),
                        state.pending.is_some(),
                        state.windows.len(),
                    ) =>
                {
                    state.unbilled_generation = Some(target_generation);
                    state.quote = None;
                    state.retained_disk_gib = 0;
                    state.last_error = None;
                    state.attempts = 0;
                    self.state.save(state).await?;
                    tracing::info!(
                        target: "cma::sandbox::funding::admission", "Sandbox generation admitted without billing: outside paid admission"
                    );
                    return Ok(());
                }
                Err(error) => return Err(error),
            };
            if !funding_rules::funding_observed_quote(
                funding_rules::QuoteSubject {
                    owner: &state.owner_id,
                    sandbox: &state.sandbox_id,
                    allocation: (
                        maximum.running,
                        maximum.cpu_millis,
                        maximum.memory_mib,
                        maximum.disk_gib,
                    ),
                },
                funding_rules::QuoteSubject {
                    owner: &quote.owner_id,
                    sandbox: &quote.sandbox_id,
                    allocation: (
                        quote.maximum_allocation.running,
                        quote.maximum_allocation.cpu_millis,
                        quote.maximum_allocation.memory_mib,
                        quote.maximum_allocation.disk_gib,
                    ),
                },
                quote.accept_before,
                now,
            ) {
                return Err(FundingError::Invalid(
                    "quote differs from owner, Sandbox or maximum allocation".into(),
                ));
            }
            state.quote = Some(quote);
            self.state.save(state).await?;
        }
        let quote_id = state
            .quote
            .as_ref()
            .expect("persisted quote")
            .quote_id
            .clone();
        let request_id = state.reserve_window_id()?;
        state.pending = Some(ReserveRequest {
            request_id,
            quote_id,
            owner_id: state.owner_id.clone(),
            sandbox_id: state.sandbox_id.clone(),
            runtime_generation: state.runtime_generation,
            operation_id: state.operation_id.clone(),
            previous_window_id: state.current.as_ref().map(|w| w.window_id.clone()),
            seconds: WINDOW_SECONDS,
            allocation,
        });
        self.state.save(state).await?;
        self.recover_pending(state).await
    }
}
