//! Persist the funding decision before a lifecycle effect or reservation.
use super::recovery::{pending_view, window_view};
use super::*;
use cma_operation_runner::fenced_timeout::provision_coverage_quote_rules::{
    provision_quote_save, QuoteAction, QuoteContext, QuoteOffer,
};
use cma_operation_runner::fenced_timeout::provision_live_funding_rules::{
    provision_live_funding, LiveFundingAction, LiveFundingAllocation, LiveFundingObservation,
    LiveFundingQuoteAnswer, LiveFundingSelection, LiveFundingWindow,
};
use cma_operation_runner::fenced_timeout::provision_pending_recovery_rules::{
    provision_pending_lookup, LookupAction, PendingLookup,
};

impl ProviderFundingAdapter {
    // formal: blocked — Resolve a live pending reservation through the provider and adopt its original window. | Durable funding record, provider recovery/reserve and Store effects | A missing pending request does not call the provider; an absent receipt may reserve only the same persisted request, and every error or present receipt retains the original provider payload. | sandbox::funding::tests::absent_receipt_replays_exact_request_and_transport_failure_does_not, sandbox::funding::tests::lost_reservation_recovers_after_restart_without_another_charge
    pub(super) async fn recover_pending(
        &self,
        state: &mut SandboxBillingState,
    ) -> Result<(), FundingError> {
        let Some(request) = state.pending.clone() else {
            return match provision_pending_lookup::<serde_json::Value, FundingError>(
                PendingLookup::NoPending,
            ) {
                LookupAction::Settled => Ok(()),
                _ => unreachable!("absent pending custody can only settle"),
            };
        };
        let recovered = self.provider.recover(&request.request_id).await;
        let found = match &recovered {
            Ok(found) => Ok(found.as_ref().map(window_view)),
            Err(error) => Err(error),
        };
        let receipt = match provision_pending_lookup(PendingLookup::Recovered {
            pending: pending_view(&request),
            found,
        }) {
            LookupAction::Failed(_) => {
                return Err(recovered.expect_err("the selected recovery failed"))
            }
            LookupAction::Admit { .. } => recovered
                .expect("the selected recovery succeeded")
                .expect("the selected recovery returned a window"),
            LookupAction::Reserve(_) => {
                // A 404 is not proof of non-commit: reserve replays the identical durable payload.
                let reserved = self.provider.reserve(request.clone()).await;
                let observed = match &reserved {
                    Ok(receipt) => Ok(window_view(receipt)),
                    Err(error) => Err(error),
                };
                match provision_pending_lookup(PendingLookup::Reserved {
                    pending: pending_view(&request),
                    reserved: observed,
                }) {
                    LookupAction::Admit { .. } => {
                        reserved.expect("the selected reservation succeeded")
                    }
                    LookupAction::Failed(_) => {
                        return Err(reserved.expect_err("the selected reservation failed"))
                    }
                    _ => unreachable!("a reservation only returns its window or its error"),
                }
            }
            _ => unreachable!("a live lookup with pending custody cannot settle without a receipt"),
        };
        self.adopt_pending(state, &request, receipt).await
    }

    // formal: blocked — Recover the original pending funding before evaluating generation, coverage, and quote. | Billing Store and provider effects | provision_live_funding and provision_quote_save authorize the next effect and retain the original provider JSON. | sandbox::funding::tests::reserve_is_durable_idempotent_and_renews_only_at_boundary
    pub(super) async fn fund(
        &self,
        sandbox: &Sandbox,
        state: &mut SandboxBillingState,
        allocation: Allocation,
        now: u64,
    ) -> Result<(), FundingError> {
        use LiveFundingAction as Action;
        use LiveFundingObservation as Observation;
        // Finish any ambiguous mutation before deciding whether to create another one.
        if matches!(
            provision_live_funding::<(), (), ()>(Observation::Pending(state.pending.is_some())),
            Action::RecoverPending
        ) {
            self.recover_pending(state).await?;
        }
        let target_generation = generation(sandbox);
        let select = |state: &SandboxBillingState| {
            Observation::Select(LiveFundingSelection {
                generation: target_generation,
                current_generation: state.runtime_generation,
                unbilled_generation: state.unbilled_generation,
                current: state.current.as_ref().map(|window| LiveFundingWindow {
                    generation: window.runtime_generation,
                    covered_until: window.covered_until,
                    allocation: LiveFundingAllocation {
                        cpu_millis: window.allocation.cpu_millis,
                        memory_mib: window.allocation.memory_mib,
                        disk_gib: window.allocation.disk_gib,
                    },
                }),
                retained_count: state.windows.len(),
                has_quote: state.quote.is_some(),
                required: LiveFundingAllocation {
                    cpu_millis: allocation.cpu_millis,
                    memory_mib: allocation.memory_mib,
                    disk_gib: allocation.disk_gib,
                },
                now,
            })
        };
        let mut observed = select(state);
        loop {
            observed = match provision_live_funding::<(), _, FundingError>(observed) {
                Action::StartUnbilledGeneration(generation) => {
                    // A later lifecycle can enroll after several excluded generations.
                    debug_assert!(
                        state.current.is_none() && state.pending.is_none() && state.windows.is_empty()
                    );
                    state.start_generation(sandbox, generation);
                    state.unbilled_generation = None;
                    state.stopped = false;
                    state.quote = None;
                    self.state.save(state).await?;
                    select(state)
                }
                Action::StartReplacementGeneration(generation) => {
                    state.start_generation(sandbox, generation);
                    state.quote = None;
                    state.stopped = false;
                    self.state.save(state).await?;
                    select(state)
                }
                Action::GenerationOverflow => return Err(FundingError::Invalid("generation overflow".into())),
                Action::WrongGeneration => return Err(FundingError::Invalid(
                    "NyxID requires the next consecutive funded runtime generation".into(),
                )),
                Action::PriorCoverage => return Err(FundingError::Retryable(
                    "prior coverage and retained evidence must finish before replacement".into(),
                )),
                Action::InsufficientAllocation => return Err(FundingError::Unfunded(
                    "confirmed window does not cover the requested allocation; a new generation is required".into(),
                )),
                Action::ExpiredCoverage => return Err(FundingError::Unfunded(
                    "coverage expired; a new authorized runtime generation is required".into(),
                )),
                Action::Funded => return Ok(()),
                Action::EvidenceBacklog => return Err(FundingError::Retryable(
                    "retained evidence backlog prevents new coverage".into(),
                )),
                Action::GetQuote => {
                    // A pre-reservation quote never substitutes for current cohort authority.
                    let maximum = maximum_allocation(sandbox);
                    let reply = match self.provider.quote(QuoteRequest {
                        owner_id: state.owner_id.clone(),
                        sandbox_id: state.sandbox_id.clone(),
                        allocation: maximum.clone(),
                    }).await {
                        Ok(quote) => LiveFundingQuoteAnswer::Offered((quote, maximum)),
                        Err(error) => {
                            let not_enrolled = matches!(error, FundingError::NotEnrolled);
                            LiveFundingQuoteAnswer::Refused { error, not_enrolled }
                        }
                    };
                    Observation::Quote {
                        reply,
                        current: state.current.is_some(),
                        pending: state.pending.is_some(),
                        retained: state.windows.len(),
                    }
                }
                Action::SaveExclusion => {
                    state.unbilled_generation = Some(target_generation);
                    state.quote = None;
                    state.retained_disk_gib = 0;
                    state.last_error = None;
                    state.attempts = 0;
                    self.state.save(state).await?;
                    tracing::info!("Sandbox generation admitted without billing: outside paid admission");
                    return Ok(());
                }
                Action::CheckQuote((quote, maximum)) => {
                    let offer = QuoteOffer {
                        quote_id: &quote.quote_id,
                        owner_id: &quote.owner_id,
                        sandbox_id: &quote.sandbox_id,
                        running: quote.maximum_allocation.running,
                        cpu_millis: quote.maximum_allocation.cpu_millis,
                        memory_mib: quote.maximum_allocation.memory_mib,
                        disk_gib: quote.maximum_allocation.disk_gib,
                        accept_before: quote.accept_before,
                        receipt: &quote.receipt,
                    };
                    let ctx = QuoteContext {
                        owner_id: &state.owner_id,
                        sandbox_id: &state.sandbox_id,
                        running: maximum.running,
                        cpu_millis: maximum.cpu_millis,
                        memory_mib: maximum.memory_mib,
                        disk_gib: maximum.disk_gib,
                        now,
                    };
                    if let QuoteAction::Invalid(detail) = provision_quote_save(offer, ctx) {
                        return Err(FundingError::Invalid(detail.into()));
                    }
                    state.quote = Some(quote);
                    self.state.save(state).await?;
                    break;
                }
                Action::CommitPending => break,
                Action::Refuse(error) => return Err(error),
                _ => unreachable!("only generation, coverage and quote observations enter funding"),
            };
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
