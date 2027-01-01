//! Bounded period reads use caller-supplied authoritative window identities.
use super::*;
use crate::measured_ledger_rules::{
    measured_ledger_period_bounds, measured_ledger_period_selection, measured_ledger_period_window,
    PeriodBounds, PeriodSelection, PeriodWindow,
};

const MAX_WINDOWS: usize = 96;
const MAX_PERIOD_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PeriodReadRequest {
    pub owner_id: String,
    pub sandbox_id: String,
    pub from_ms: u64,
    pub to_ms: u64,
    pub source_cutoff_ms: u64,
    /// Ordered exact window identities from the allocation/settlement plan.
    pub windows: Vec<EvidenceScope>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectedWindow {
    pub revision: u64,
    pub reference: CorrectionReference,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExactPeriodReadRequest {
    pub period: PeriodReadRequest,
    pub selected: Vec<SelectedWindow>,
}

impl<T: IndexedBackfillTransactions> MeasuredLedger<'_, T> {
    /// Read all named windows at one custody snapshot. A missing window or
    /// discontinuity refuses the period; no missing observation becomes zero.
    // formal: core — MongoDB snapshot read delegates to the original latest selection path through measured_ledger_period_selection. | measured_ledger_rules::measured_ledger_period_selection
    pub async fn read_period(
        &self,
        request: PeriodReadRequest,
    ) -> Result<Vec<FrozenEvidence>, CaptureError> {
        self.read_selected_period(request, None).await
    }

    // formal: core — MongoDB snapshot read delegates the supplied exact references through measured_ledger_period_selection. | measured_ledger_rules::measured_ledger_period_selection
    pub async fn read_exact_period(
        &self,
        request: ExactPeriodReadRequest,
    ) -> Result<Vec<FrozenEvidence>, CaptureError> {
        self.read_selected_period(request.period, Some(&request.selected))
            .await
    }

    // formal: core — MongoDB snapshot reads use measured_ledger_period_bounds and measured_ledger_period_selection for the entire requested period. | measured_ledger_rules::measured_ledger_period_bounds
    async fn read_selected_period(
        &self,
        request: PeriodReadRequest,
        references: Option<&[SelectedWindow]>,
    ) -> Result<Vec<FrozenEvidence>, CaptureError> {
        if !measured_ledger_period_bounds(
            &PeriodBounds {
                from_ms: request.from_ms,
                to_ms: request.to_ms,
                cutoff_ms: request.source_cutoff_ms,
            },
            request.windows.len(),
            references.map(<[SelectedWindow]>::len),
            MAX_WINDOWS,
        ) {
            return Err(CaptureError::Unavailable);
        }
        let mut next_start = request.from_ms;
        for scope in &request.windows {
            let end = measured_ledger_period_window(
                &request.owner_id,
                &request.sandbox_id,
                next_start,
                request.to_ms,
                &PeriodWindow {
                    owner: &scope.owner_id,
                    sandbox: &scope.sandbox_id,
                    from_ms: scope.from_ms,
                    to_ms: scope.to_ms,
                },
            )
            .ok_or(CaptureError::Unavailable)?;
            scope.stream_id().map_err(|_| CaptureError::Corrupt)?;
            next_start = end;
        }
        if !measured_ledger_exact_coordinate(next_start, request.to_ms) {
            return Err(CaptureError::Unavailable);
        }
        let mut session = self
            .sources
            .database
            .client()
            .start_session()
            .snapshot(true)
            .await
            .map_err(|_| CaptureError::Unavailable)?;
        let mut selected = Vec::with_capacity(request.windows.len());
        let mut bytes = 0;
        for (index, scope) in request.windows.into_iter().enumerate() {
            let (history, _) = self
                .history(
                    &scope.stream_id().map_err(|_| CaptureError::Corrupt)?,
                    &scope,
                    &mut session,
                )
                .await?;
            let exact = references.map(|selected| {
                let window = &selected[index];
                PeriodSelection {
                    revision: window.revision,
                    evidence_id: &window.reference.evidence_id,
                    digest: &window.reference.evidence_sha256,
                }
            });
            let evidence = history
                .into_iter()
                .rev()
                .find(|batch| {
                    measured_ledger_period_selection(
                        &PeriodSelection {
                            revision: batch.revision(),
                            evidence_id: batch.evidence_id(),
                            digest: batch.evidence_sha256(),
                        },
                        batch.source_cutoff_ms(),
                        request.source_cutoff_ms,
                        exact.as_ref(),
                    )
                })
                .ok_or(CaptureError::Unavailable)?;
            let incoming = serde_json::to_vec(&evidence)
                .map_err(|_| CaptureError::Corrupt)?
                .len();
            bytes = checked_history_bytes(bytes, incoming, MAX_PERIOD_BYTES)?;
            selected.push(evidence);
        }
        if session.snapshot_time().is_none() {
            return Err(CaptureError::Unavailable);
        }
        Ok(selected)
    }
}
