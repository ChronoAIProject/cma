use super::*;

impl ProviderFundingAdapter {
    // formal: blocked — Apply funding_evidence_action, funding_history_prefix and funding_ack_cursor around the ordered scan, freeze, provider acknowledgement and fenced save | funding_ports::evidence_is_frozen_before_send_and_cursor_survives_restart
    pub(super) async fn emit_evidence(
        &self,
        state: &mut SandboxBillingState,
        now: u64,
    ) -> Result<(), FundingError> {
        while let Some(first) = state.windows.first() {
            use funding_rules::FundingEvidenceAction;
            match funding_rules::funding_evidence_action(
                first.window.covered_until,
                now,
                first.evidence.is_some(),
            ) {
                FundingEvidenceAction::Wait => break,
                FundingEvidenceAction::AlreadyFrozen => {}
                FundingEvidenceAction::Freeze => {
                    let after = funding_rules::funding_scan_cursor(
                        state.evidence_cursor,
                        state.evidence_scan_cursor,
                    );
                    let events = self
                        .state
                        .events(&SandboxId(state.sandbox_id.clone()), after)
                        .await?;
                    let window = first.window.clone();
                    // Skip only pre-enrollment history, never an acknowledged consumer range.
                    // Bounded pages advance durably so an older Sandbox cannot starve here.
                    let history: Vec<_> = events
                        .iter()
                        .map(|event| funding_rules::FundingHistoryRow {
                            revision: event.revision,
                            ended_at: event.ended_at,
                            sandbox: event.sandbox_id.as_str(),
                            owner: event.owner.as_str(),
                        })
                        .collect();
                    let cursor = funding_rules::funding_history_prefix(
                        state.evidence_cursor,
                        after,
                        window.covered_from,
                        &window.sandbox_id,
                        &window.owner_id,
                        &history,
                    )
                    .ok_or_else(|| {
                        FundingError::Invalid(
                            "pre-enrollment ledger identity or revision gap".into(),
                        )
                    })?;
                    if cursor != after {
                        state.evidence_scan_cursor = cursor;
                        self.state.save(state).await?;
                    }
                    let after = funding_rules::funding_scan_cursor(
                        state.evidence_cursor,
                        state.evidence_scan_cursor,
                    );
                    let events: Vec<_> = events
                        .into_iter()
                        .filter(|event| funding_rules::funding_scan_row(after, event.revision))
                        .collect();
                    let Some(intervals) = intervals(&events, after, &window, now)? else {
                        break;
                    };

                    let payload = EvidenceRequest {
                        window_id: window.window_id.clone(),
                        owner_id: window.owner_id.clone(),
                        sandbox_id: window.sandbox_id.clone(),
                        runtime_generation: window.runtime_generation,
                        intervals,
                    };
                    state.windows[0].evidence = Some(payload);
                    // Freeze before send: even additional same-second ledger events cannot
                    // change a payload after NyxID may have accepted it.
                    self.state.save(state).await?;
                }
            }
            let first = &state.windows[0];
            let payload = first.evidence.as_ref().expect("frozen evidence");
            // Retain an observation straddling the next window for exact replay there.
            let coordinates: Vec<_> = payload
                .intervals
                .iter()
                .map(|interval| (interval.revision, interval.ended_at))
                .collect();
            let cursor = funding_rules::funding_ack_cursor(
                &coordinates,
                first.window.covered_until,
                state.evidence_cursor,
            );
            self.provider.settle(payload.clone()).await?;

            // A failed acknowledgement must leave the frozen window available for replay,
            // including when reconciliation saves error metadata on the original state.
            let mut acknowledged = state.clone();
            acknowledged.evidence_cursor = cursor;
            acknowledged.windows.remove(0);
            self.state.save(&mut acknowledged).await?;
            *state = acknowledged;
        }
        Ok(())
    }
}

// formal: core — Project the shared usage arithmetic result and materialize the exact ordered rows from funding_interval_prefix | funding_rules::funding_interval_prefix
pub(super) fn intervals(
    events: &[UsageEvent],
    after: u64,
    window: &FundingWindow,
    now: u64,
) -> Result<Option<Vec<EvidenceInterval>>, FundingError> {
    use funding_rules::{
        FundingHistoryRow, FundingIntervalBounds, FundingIntervalRefusal, FundingIntervalRow,
    };
    let rows: Vec<_> = events
        .iter()
        .map(|event| {
            let calculated = funding_rules::elapsed_usage(event.started_at, event.ended_at)
                .and_then(|elapsed| event.allocation.usage(elapsed).ok());
            FundingIntervalRow {
                identity: FundingHistoryRow {
                    revision: event.revision,
                    ended_at: event.ended_at,
                    sandbox: event.sandbox_id.as_str(),
                    owner: event.owner.as_str(),
                },
                started_at: event.started_at,
                capacity: capacity_coordinates(&event.allocation),
                measured_quantity: quantity_coordinates(&event.quantity),
                calculated_quantity: calculated.as_ref().map(quantity_coordinates),
            }
        })
        .collect();
    let selection = funding_rules::funding_interval_prefix(
        &rows,
        after,
        FundingIntervalBounds {
            sandbox: &window.sandbox_id,
            owner: &window.owner_id,
            from: window.covered_from,
            until: window.covered_until,
            now,
            capacity: capacity_coordinates(&window.allocation),
        },
    )
    .map_err(|refusal| {
        let detail = match refusal {
            FundingIntervalRefusal::RevisionOverflow => "usage revision overflow",
            FundingIntervalRefusal::ForeignOrGap => "retained usage revision or owner differs",
            FundingIntervalRefusal::Negative => "negative retained interval",
            FundingIntervalRefusal::Quantity => "retained usage arithmetic differs",
            FundingIntervalRefusal::Future => "retained usage cannot attest the future",
            FundingIntervalRefusal::GapOrOverlap => "retained usage leaves a gap or overlap",
            FundingIntervalRefusal::OverAllocation => {
                "observed allocation exceeds confirmed funding"
            }
            FundingIntervalRefusal::TooMany => "funded window exceeds evidence interval limit",
        };
        FundingError::Invalid(detail.into())
    })?;
    Ok(selection.map(|indices| {
        indices
            .into_iter()
            .map(|index| {
                let event = &events[index];
                EvidenceInterval {
                    revision: event.revision,
                    started_at: event.started_at,
                    ended_at: event.ended_at,
                    allocation: event.allocation.clone(),
                    quantity: event.quantity.clone(),
                }
            })
            .collect()
    }))
}

// formal: no decision — Project all fields of the shared Usage Totals type.
fn quantity_coordinates(
    quantity: &layer2_core::sandbox_usage::UsageTotals,
) -> (u64, u64, u64, u64) {
    (
        quantity.uptime_seconds,
        quantity.cpu_millis_seconds,
        quantity.memory_mib_seconds,
        quantity.disk_gib_seconds,
    )
}
