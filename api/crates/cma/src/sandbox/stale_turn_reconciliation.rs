//! Observe admitted turns without competing with their existing output recorder.

use std::{collections::HashMap, sync::Arc, time::Duration};

use layer2_core::{
    agent_ownership::OwnershipCoordinator,
    operation_keys::{DerivedOpKey, DeterministicKeyTree},
    sandbox::{
        agent_io::AdmittedAgentCommand,
        store::{
            open_send_rules::{turn_check, TurnCheck},
            SandboxStoreError, StaleTurnSettlement,
        },
    },
    AgentId,
};
use layer3_adapter::{
    stale_turn::{StaleTurnHold, StaleTurnProducer, MAX_SEAL_BYTES},
    wire::v4::StaleTurnStopRequest,
    RuntimeHandle, SandboxAdapter,
};
use mongodb::bson::{DateTime, Document};
use tokio::{
    sync::watch,
    task::JoinHandle,
    time::{Instant, MissedTickBehavior},
};

use super::LiveAgentRegistry;
use crate::{
    background::{self, BackgroundWork},
    store::{
        stale_turns::{Candidate, Observation, OwnedPosition, Page, ProofBudget, StaleTurnStore},
        MongoSandboxStore,
    },
    worker_supervision::{self, Activity},
};

const NAME: &str = "agent_stale_turn_reconciliation";
const INTERVAL: Duration = Duration::from_secs(30);
const SWEEP_DEADLINE: Duration = Duration::from_secs(10);
const INVESTIGATION_DEADLINE: Duration = Duration::from_secs(5);
const MAX_INVESTIGATIONS: usize = 4;
const HOLD_CAPACITY: usize = 512;
const HOLD_INTERVAL: Duration = Duration::from_secs(60);

#[cfg(test)]
mod partial_tests;
#[cfg(test)]
mod unclear_send_tests;
#[cfg(test)]
pub(crate) use partial_tests::assert_unsealed_probe;
#[cfg(test)]
pub(crate) use unclear_send_tests::UnclearSendCheck;

pub(super) struct Worker {
    store: StaleTurnStore,
    ownership: Arc<OwnershipCoordinator>,
    registry: Arc<LiveAgentRegistry>,
    terminal_adapter: Option<Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>>,
    automatic_stops: bool,
    owned_position: OwnedPosition,
    work: BackgroundWork,
    /// Paces the checks of reported Agents, so they never move the interval.
    asks: BackgroundWork,
    reported: HashMap<Candidate, (&'static str, Instant)>,
}

impl Worker {
    pub(super) fn new(
        store: Arc<MongoSandboxStore>,
        ownership: Arc<OwnershipCoordinator>,
        registry: Arc<LiveAgentRegistry>,
        terminal_adapter: Option<Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>>,
    ) -> Self {
        Self {
            store: StaleTurnStore::new(store),
            ownership,
            registry,
            terminal_adapter,
            automatic_stops: true,
            owned_position: OwnedPosition::default(),
            work: BackgroundWork::new(background::shared(), NAME, SWEEP_DEADLINE, INTERVAL),
            asks: BackgroundWork::new(background::shared(), NAME, SWEEP_DEADLINE, Duration::ZERO),
            reported: HashMap::new(),
        }
    }

    pub(super) fn with_automatic_stops(mut self, enabled: bool) -> Self {
        self.automatic_stops = enabled;
        self
    }

    pub(super) fn spawn(
        self,
        shutdown: watch::Receiver<bool>,
        activity: Activity,
    ) -> JoinHandle<()> {
        worker_supervision::spawn(
            self,
            activity,
            shutdown,
            |worker, activity, mut shutdown| {
                Box::pin(async move {
                    let mut ticker = tokio::time::interval(INTERVAL);
                    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
                    let registry = worker.registry.clone();
                    let asks = worker.asks.clone();
                    loop {
                        activity.waiting(INTERVAL + SWEEP_DEADLINE, "stale_turn_scan");
                        tokio::select! {
                            _ = shutdown.changed() => break,
                            _ = ticker.tick() => {
                                activity.scheduled();
                                let _scan = activity.reconciliation();
                                let work = worker.work.clone();
                                if work.run(|| worker.sweep()).await.is_err() {
                                    outcome("sweep_unavailable");
                                }
                            }
                            // After a failure the reports wait for its retry
                            // delay. The interval checks the same records.
                            agents = async {
                                tokio::time::sleep_until(asks.next_run_at()).await;
                                registry.unclear_sends.take().await
                            } => {
                                activity.scheduled();
                                let _scan = activity.reconciliation();
                                if asks.run(|| worker.ask_now(&agents)).await.is_err() {
                                    outcome("sweep_unavailable");
                                }
                            }
                        }
                    }
                })
            },
            |_| Box::pin(async {}),
        )
    }

    async fn sweep(&mut self) -> Result<(), SandboxStoreError> {
        if !self.ownership.is_ready() {
            outcome("ownership_unavailable");
            return Ok(());
        }
        if self.terminal_adapter.is_some() {
            return self.sweep_owned().await;
        }
        let Some(lease) = self.store.claim().await.map_err(store_error)? else {
            outcome("scan_busy");
            return Ok(());
        };
        let page = self.store.page(&lease).await.map_err(store_error)?;
        let examined = self.observe_page(&page.rows, lease.now).await?;
        let last_examined = examined
            .checked_sub(1)
            .map(|index| command_key(&page.rows[index]))
            .transpose()?;
        let eof = page.eof && examined == page.rows.len();
        if self
            .store
            .advance(&lease, last_examined, eof)
            .await
            .map_err(store_error)?
        {
            outcome("complete");
        } else {
            outcome("scan_lease_lost");
        }
        Ok(())
    }

    async fn sweep_owned(&mut self) -> Result<(), SandboxStoreError> {
        let lane = self.owned_position.next_lane();
        let agents: Vec<_> = self
            .ownership
            .owned()
            .await
            .into_iter()
            .filter(|authority| authority.is_current())
            .map(|authority| authority.token.agent_id.clone())
            .collect();
        let page = self
            .store
            .owned_page(&agents, &self.owned_position, lane)
            .await
            .map_err(store_error)?;
        let examined = self.observe_owned(&page).await?;
        self.owned_position
            .advance(lane, &page, examined)
            .map_err(store_error)?;
        outcome("complete");
        Ok(())
    }

    /// Check the open turns of these Agents now. The scan position stays, so
    /// the next interval still covers every other turn.
    // formal: blocked — Read the open turns of the reported Agents once and keep the scan position. | MongoDB driver | The query returns the rows, and the shared rules decide on each of them. | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::stale_turn_tests::settlement::unclear_send::stale_turn_unclear_send_is_asked_about_by_the_running_loop
    async fn ask_now(&mut self, agents: &[AgentId]) -> Result<(), SandboxStoreError> {
        let mut position = OwnedPosition::default();
        let lane = position.next_lane();
        let page = self
            .store
            .owned_page(agents, &position, lane)
            .await
            .map_err(store_error)?;
        self.observe_owned(&page).await?;
        outcome("reported_turns_checked");
        Ok(())
    }

    // formal: no decision — Read the database clock of this page.
    async fn observe_owned(&mut self, page: &Page) -> Result<usize, SandboxStoreError> {
        let Some(row) = page.rows.first() else {
            return Ok(0);
        };
        let now = *row
            .get_datetime("scan_now")
            .map_err(|_| SandboxStoreError::Corrupt("stale-turn scan clock is invalid".into()))?;
        self.observe_page(&page.rows, now).await
    }

    async fn observe_page(
        &mut self,
        rows: &[Document],
        now: DateTime,
    ) -> Result<usize, SandboxStoreError> {
        let stop_investigating = Instant::now() + INVESTIGATION_DEADLINE;
        self.reported
            .retain(|_, (_, until)| *until > Instant::now());
        let mut examined = 0;
        let mut investigations = 0;
        let mut oldest = None;
        for row in rows {
            if !self.ownership.is_ready()
                || investigations == MAX_INVESTIGATIONS
                || Instant::now() >= stop_investigating
            {
                break;
            }
            command_key(row)?;
            examined += 1;
            let Some(candidate) = Candidate::from_row(row, now) else {
                continue;
            };
            // A requested Stop is authorized by its own durable control. An
            // ordinary quiet turn still needs the separate automatic-stop opt-in.
            // Asking whether a send ever arrived stops nothing and needs neither.
            let check = turn_check(
                self.terminal_adapter.is_some(),
                self.automatic_stops,
                candidate.interrupt.is_some(),
                Candidate::send_state(row),
            );
            let can_ask = check != TurnCheck::Observe;
            if let Some(reason) = Candidate::early_hold(row, can_ask) {
                self.report_hold(candidate, reason);
                continue;
            }
            investigations += 1;
            let mut budget = ProofBudget::default();
            let observation = tokio::time::timeout_at(stop_investigating, async {
                if can_ask {
                    self.store
                        .observe_for_terminal(&candidate, now, &mut budget)
                        .await
                } else {
                    self.store.observe(&candidate, now, &mut budget).await
                }
            })
            .await;
            let reason = match observation {
                Ok(Ok(Observation::Progressing)) => {
                    self.reported.remove(&candidate);
                    tracing::info!(
                        command_id = %candidate.command,
                        reason = "progressing",
                        "Stale turn reconciliation decision"
                    );
                    outcome("progressing");
                    continue;
                }
                Ok(Ok(Observation::Hold(reason))) => reason,
                Ok(Ok(Observation::Quiet {
                    target,
                    age,
                    mut evidence,
                })) => {
                    evidence.prewrite_only |= check == TurnCheck::Ask;
                    oldest = Some(oldest.map_or(age, |previous: u64| previous.max(age)));
                    let terminal = tokio::time::timeout_at(
                        stop_investigating,
                        self.try_terminal(
                            &candidate,
                            now,
                            target,
                            evidence,
                            &mut budget,
                            |runtime| {
                                can_ask.then_some(())?;
                                self.terminal_adapter.as_ref()?.stale_turn_producer(runtime)
                            },
                        ),
                    )
                    .await;
                    match terminal {
                        Ok(Ok(())) => {
                            self.reported.remove(&candidate);
                            outcome("terminal_recorded");
                            continue;
                        }
                        Ok(Err(reason)) => reason,
                        Err(_) => "terminal_investigation_timeout",
                    }
                }
                Ok(Err(error)) => error.outcome(),
                Err(_) => "observation_timeout",
            };
            self.report_hold(candidate, reason);
        }
        metrics::histogram!("cma_stale_turn_scan_rows").record(examined as f64);
        if let Some(age) = oldest {
            metrics::histogram!("cma_stale_turn_oldest_eligible_age_seconds").record(age as f64);
        }
        Ok(examined)
    }

    async fn try_terminal<'producer>(
        &self,
        candidate: &Candidate,
        now: DateTime,
        target: super::LiveAgentTarget,
        evidence: Box<crate::store::stale_turns::QuietTurn>,
        budget: &mut ProofBudget,
        producer_for: impl FnOnce(&RuntimeHandle) -> Option<&'producer dyn StaleTurnProducer>,
    ) -> Result<(), &'static str> {
        let authority = self
            .ownership
            .local(&target.agent_id)
            .await
            .ok_or("owner_elsewhere")?;
        authority
            .run(async {
                if !self
                    .registry
                    .owned_target_is_recording(&target, &authority.token)
                {
                    return Err("recorder_unavailable");
                }
                let expected = StaleTurnSettlement::receipt_target(
                    &evidence.snapshot,
                    &evidence.parent,
                    &evidence.command,
                    &authority.token,
                )
                .map_err(|_| "terminal_evidence_unavailable")?;
                let stop_key = stop_operation_key(&evidence.command)?;
                let producer =
                    producer_for(&expected.runtime).ok_or("producer_seal_unavailable")?;
                let awaiting_input = candidate.interrupt.is_none()
                    && expected.stream_id.is_some()
                    && StaleTurnSettlement::may_ask_now(
                        &evidence.snapshot.agent,
                        &evidence.command,
                        &layer2_core::now_rfc3339(),
                    )
                    && evidence
                        .snapshot
                        .checkpoint
                        .as_ref()
                        .is_some_and(|cp| cp.assembly.is_empty());
                // Reserve the response allowance even if decoding fails or the
                // probe is cancelled after reading part of the body.
                let allowance = budget.remaining().min(MAX_SEAL_BYTES as i64);
                if allowance == 0 {
                    return Err("proof_byte_budget");
                }
                budget.charge(allowance).map_err(|error| error.outcome())?;
                let declined = if awaiting_input {
                    let request = StaleTurnStopRequest {
                        rt_op_id: stop_key.to_string(),
                        target: expected.clone(),
                    };
                    match producer
                        .decline_unwritten(&request, allowance as usize)
                        .await
                    {
                        Ok(proof) => Some(proof),
                        Err(StaleTurnHold::CanonicalResult) => return Err("canonical_result"),
                        Err(StaleTurnHold::Unsupported) if evidence.prewrite_only => {
                            return Err("producer_seal_unavailable")
                        }
                        Err(StaleTurnHold::Unsupported | StaleTurnHold::Unconfirmed) => None,
                    }
                } else {
                    None
                };
                let is_refusal = declined.is_some();
                let observed = if let Some(receipt) = declined {
                    Ok(receipt)
                } else {
                    // An early probe cannot stop a running prompt.
                    if evidence.prewrite_only {
                        return Err("producer_seal_unconfirmed");
                    }
                    if awaiting_input {
                        budget.charge(allowance).map_err(|error| error.outcome())?;
                    }
                    producer
                        .observe_stale_turn_seal(&expected, allowance as usize)
                        .await
                };
                let producer_evidence = match observed {
                    Ok(evidence) => evidence,
                    Err(StaleTurnHold::Unsupported) => return Err("producer_seal_unavailable"),
                    Err(StaleTurnHold::CanonicalResult) => return Err("canonical_result"),
                    Err(StaleTurnHold::Unconfirmed) => {
                        // A partial candidate may only read a stop already
                        // admitted while the assembly was empty.
                        if evidence
                            .snapshot
                            .checkpoint
                            .as_ref()
                            .is_some_and(|checkpoint| !checkpoint.assembly.is_empty())
                        {
                            return Err("output_uncommitted");
                        }
                        let fresh = self
                            .store
                            .observe_for_terminal(candidate, now, budget)
                            .await
                            .map_err(|error| error.outcome())?;
                        let Observation::Quiet {
                            target: current,
                            evidence,
                            ..
                        } = fresh
                        else {
                            return Err("identity_changed");
                        };
                        let confirmed = StaleTurnSettlement::target(
                            &evidence.snapshot,
                            &evidence.parent,
                            &evidence.command,
                            &authority.token,
                        )
                        .map_err(|_| "terminal_evidence_unavailable")?;
                        if current != target
                            || confirmed != expected
                            || stop_operation_key(&evidence.command)? != stop_key
                        {
                            return Err("identity_changed");
                        }
                        if !self
                            .registry
                            .owned_target_is_recording(&target, &authority.token)
                        {
                            return Err("recorder_unavailable");
                        }
                        let request = StaleTurnStopRequest {
                            rt_op_id: stop_key.to_string(),
                            target: confirmed,
                        };
                        return match producer.request_stale_turn_stop(&request).await {
                            Ok(()) => Err("producer_stop_pending"),
                            Err(StaleTurnHold::CanonicalResult) => Err("canonical_result"),
                            Err(StaleTurnHold::Unsupported | StaleTurnHold::Unconfirmed) => {
                                Err("producer_seal_unconfirmed")
                            }
                        };
                    }
                };
                let seal = producer_evidence.seal;
                let valid = if is_refusal {
                    seal.matches_unwritten(&expected) && seal.stop_receipt_id == stop_key.as_str()
                } else {
                    seal.matches_admitted_stop(&expected, stop_key.as_str())
                };
                if !valid {
                    return Err("producer_seal_unconfirmed");
                }
                let seal_bytes = serde_json::to_vec(&seal)
                    .map_err(|_| "producer_seal_unconfirmed")?
                    .len();
                if producer_evidence.bytes_read.max(seal_bytes) > allowance as usize {
                    return Err("proof_byte_budget");
                }
                // Read a new majority snapshot after the probe. Only the attached
                // recorder can drain retained frames and advance this checkpoint.
                let fresh = self
                    .store
                    .observe_for_terminal(candidate, now, budget)
                    .await
                    .map_err(|error| error.outcome())?;
                let evidence = match fresh {
                    Observation::Quiet {
                        target: current,
                        evidence,
                        ..
                    } if current == target => evidence,
                    Observation::Hold(reason) => return Err(reason),
                    Observation::Progressing => return Err("progressing"),
                    Observation::Quiet { .. } => return Err("identity_changed"),
                };
                if stop_operation_key(&evidence.command)? != stop_key {
                    return Err("identity_changed");
                }
                if !self
                    .registry
                    .owned_target_is_recording(&target, &authority.token)
                {
                    return Err("recorder_unavailable");
                }
                let settlement = StaleTurnSettlement::prepare_with_stop(
                    evidence.snapshot,
                    evidence.parent,
                    evidence.command,
                    authority.token.clone(),
                    seal,
                    layer2_core::now_rfc3339(),
                    candidate.interrupt.clone(),
                )
                .map_err(|_| "terminal_evidence_unavailable")?;
                Box::pin(self.store.settle(&settlement, budget))
                    .await
                    .map_err(|error| match error {
                        _ if budget.remaining() == 0 => "proof_byte_budget",
                        SandboxStoreError::Conflict => "terminal_conflict",
                        _ => "terminal_unconfirmed",
                    })
            })
            .await
            .map_err(|_| "owner_changed")?
    }

    fn report_hold(&mut self, candidate: Candidate, reason: &'static str) {
        if self
            .reported
            .get(&candidate)
            .is_some_and(|(previous, _)| *previous == reason)
        {
            return;
        }
        tracing::info!(
            command_id = %candidate.command,
            reason,
            "Stale turn reconciliation decision"
        );
        if self.reported.len() < HOLD_CAPACITY || self.reported.contains_key(&candidate) {
            self.reported
                .insert(candidate, (reason, Instant::now() + HOLD_INTERVAL));
        }
        metrics::counter!("cma_stale_turn_hold_total", "reason" => reason).increment(1);
    }
}

fn stop_operation_key(command: &AdmittedAgentCommand) -> Result<DerivedOpKey, &'static str> {
    let dispatch = command
        .work
        .dispatch
        .as_ref()
        .ok_or("terminal_evidence_unavailable")?;
    // A writer takeover changes the authority header, but the admitted dispatch stays fixed.
    let claim = &dispatch.claim;
    Ok(DeterministicKeyTree::new(
        claim.agent_id.as_str(),
        claim.command_id.as_str(),
        claim.fence,
    )
    .supervisor_operation_key("stale_turn_stop"))
}

fn command_key(row: &Document) -> Result<&str, SandboxStoreError> {
    row.get_str("_id")
        .map_err(|_| SandboxStoreError::Corrupt("stale-turn scan cursor is invalid".into()))
}

fn outcome(outcome: &'static str) {
    metrics::counter!("cma_stale_turn_reconciliation_total", "outcome" => outcome).increment(1);
}

fn store_error(error: crate::store::stale_turns::ScanError) -> SandboxStoreError {
    outcome(error.outcome());
    SandboxStoreError::Unavailable(error.to_string())
}
