//! Observe admitted turns without competing with their existing output recorder.

use std::{collections::HashMap, sync::Arc, time::Duration};

use cma_core_store::stale_turns::terminal_rules::{
    check_end, decline_action, investigation_plan, observation_action, proof_valid, select_check,
    settlement_hold, terminal_action, terminal_fence, CheckAction, CheckMode, DeclineAction,
    DeclineCheck, ObservationAction, ObservationUse, ProducerRefusal, ProofCheck, TerminalAction,
    TerminalAnswer, TurnFence, TurnObservation, OBSERVATION_TIMEOUT, TERMINAL_TIMEOUT,
};
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::{Authority, OwnershipCoordinator},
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
use tokio::{sync::watch, task::JoinHandle, time::Instant};

use super::LiveAgentRegistry;
use crate::{
    background::{self, BackgroundWork},
    store::{
        stale_turns::{
            visits::{CheckEnd, Choice, TurnChecks, TurnVisits, VisitLimits},
            Candidate, Lane, Observation, OwnedPosition, Page, QuietTurn, StaleTurnStore,
            TurnReading,
        },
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
/// A round of the sweep visits both lanes, one in each interval.
const ROUND: Duration = Duration::from_secs(2 * INTERVAL.as_secs());
const LIMITS: VisitLimits = VisitLimits {
    window: INVESTIGATION_DEADLINE,
    checks: MAX_INVESTIGATIONS,
    round: ROUND,
};

#[cfg(test)]
mod partial_tests;
#[cfg(test)]
mod unclear_send_tests;
#[cfg(test)]
pub(crate) use partial_tests::assert_unsealed_probe;
#[cfg(test)]
pub(crate) use unclear_send_tests::UnclearSendCheck;

pub(super) struct Worker {
    checks: Checks,
    visits: TurnVisits,
    owned_position: OwnedPosition,
    work: BackgroundWork,
    /// Paces the checks of reported Agents, so they never move the interval.
    asks: BackgroundWork,
}

/// What one check of a turn needs.
struct Checks {
    store: StaleTurnStore,
    ownership: Arc<OwnershipCoordinator>,
    registry: Arc<LiveAgentRegistry>,
    terminal_adapter: Option<Arc<dyn SandboxAdapter>>,
    automatic_stops: bool,
    reported: HashMap<Candidate, (&'static str, Instant)>,
    /// The database clock of the page.
    now: DateTime,
    /// The longest quiet time on the page.
    oldest: Option<u64>,
}

impl Worker {
    pub(super) fn new(
        store: Arc<MongoSandboxStore>,
        ownership: Arc<OwnershipCoordinator>,
        registry: Arc<LiveAgentRegistry>,
        terminal_adapter: Option<Arc<dyn SandboxAdapter>>,
    ) -> Self {
        Self {
            checks: Checks {
                store: StaleTurnStore::new(store),
                ownership,
                registry,
                terminal_adapter,
                automatic_stops: true,
                reported: HashMap::new(),
                now: DateTime::from_millis(0),
                oldest: None,
            },
            visits: TurnVisits::default(),
            owned_position: OwnedPosition::default(),
            work: BackgroundWork::new(background::shared(), NAME, SWEEP_DEADLINE, INTERVAL),
            asks: BackgroundWork::new(background::shared(), NAME, SWEEP_DEADLINE, Duration::ZERO),
        }
    }

    pub(super) fn with_automatic_stops(mut self, enabled: bool) -> Self {
        self.checks.automatic_stops = enabled;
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
                    let registry = worker.checks.registry.clone();
                    let (work, asks) = (worker.work.clone(), worker.asks.clone());
                    loop {
                        // The shared budget sets the time, so a refused check
                        // does not wait for a whole interval.
                        let next = work.next_run_at();
                        let wait = next.saturating_duration_since(Instant::now());
                        activity.waiting(wait + SWEEP_DEADLINE, "stale_turn_scan");
                        tokio::select! {
                            _ = shutdown.changed() => break,
                            _ = tokio::time::sleep_until(next) => {
                                activity.scheduled();
                                let _scan = activity.reconciliation();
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
        if !self.checks.ownership.is_ready() {
            outcome("ownership_unavailable");
            return Ok(());
        }
        if self.checks.terminal_adapter.is_some() {
            return self.sweep_owned().await;
        }
        let Some(lease) = self.checks.store.claim().await.map_err(store_error)? else {
            outcome("scan_busy");
            return Ok(());
        };
        let page = self.checks.store.page(&lease).await.map_err(store_error)?;
        let examined = self.observe_page(&page.rows, lease.now).await?;
        let last_examined = examined
            .checked_sub(1)
            .map(|index| command_key(&page.rows[index]))
            .transpose()?;
        let eof = page.eof && examined == page.rows.len();
        // Another replica may read the next page, so nothing else is kept here.
        self.visits.pass_ended();
        if self
            .checks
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
            .checks
            .ownership
            .owned()
            .await
            .into_iter()
            .filter(|authority| authority.is_current())
            .map(|authority| authority.token.agent_id.clone())
            .collect();
        let page = self
            .checks
            .store
            .owned_page(&agents, &self.owned_position, lane)
            .await
            .map_err(store_error)?;
        let examined = self.observe_owned(&page).await?;
        let restarts = self
            .owned_position
            .advance(lane, &page, examined)
            .map_err(store_error)?;
        // Only turns of this lane are checked.
        if restarts && lane == Lane::InProgress {
            self.visits.pass_ended();
        }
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
            .checks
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
        self.checks.now = now;
        self.checks.oldest = None;
        self.checks
            .reported
            .retain(|_, (_, until)| *until > Instant::now());
        let examined = self.visits.page(rows, LIMITS, &mut self.checks).await?;
        metrics::histogram!("cma_stale_turn_scan_rows").record(examined as f64);
        if let Some(age) = self.checks.oldest.take() {
            metrics::histogram!("cma_stale_turn_oldest_eligible_age_seconds").record(age as f64);
        }
        Ok(examined)
    }
}

impl TurnChecks for Checks {
    type Plan = TurnCheck;
    type Error = SandboxStoreError;

    // formal: no decision — Carry the current ownership readiness.
    fn is_ready(&self) -> bool {
        self.ownership.is_ready()
    }

    // formal: blocked — Read the candidate and report an early hold before returning its check. | BSON row reader and hold reporting | Pass the mode from turn_check and investigation_plan and execute the result of select_check from Core Store. | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::stale_turn_tests::settlement::unclear_send::stale_turn_running_send_is_asked_about_only_after_its_claim
    fn choose(&mut self, row: &Document) -> Result<Option<Choice<TurnCheck>>, SandboxStoreError> {
        command_key(row)?;
        let Some(candidate) = Candidate::from_row(row, self.now) else {
            return Ok(None);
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
        let plan = investigation_plan(check_mode(check), false);
        let (check, hold) = select_check(check, Candidate::early_hold(row, plan.for_terminal));
        if let Some(reason) = hold {
            self.report_hold(candidate.clone(), reason);
        }
        Ok(Some((candidate, check)))
    }

    // formal: no decision — Box the existing check future for TurnChecks.
    fn check<'a>(
        &'a mut self,
        candidate: &'a Candidate,
        check: TurnCheck,
        reading: &'a mut TurnReading,
        stop: Instant,
    ) -> BoxFuture<'a, CheckEnd> {
        Box::pin(self.check_and_report(candidate, check, reading, stop))
    }
}

impl Checks {
    // formal: blocked — Await the investigation, then apply the report change selected by Core Store check_end. | async investigation and hold reporting | Supply the exact returned end or hold to the rule before touching the report. | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::stale_turn_tests::settlement::unclear_send::stale_turn_reports_leave_the_interval_on_time
    async fn check_and_report(
        &mut self,
        candidate: &Candidate,
        check: TurnCheck,
        reading: &mut TurnReading,
        stop: Instant,
    ) -> CheckEnd {
        match check_end(self.investigate(candidate, check, reading, stop).await) {
            CheckAction::Clear(end) => {
                self.reported.remove(candidate);
                end
            }
            CheckAction::Report { reason, end } => {
                self.report_hold(candidate.clone(), reason);
                end
            }
        }
    }

    /// Observe the turn, and end it when the runtime proves its end.
    // formal: blocked — Run observation and terminal handling under the same absolute deadline. | Tokio deadline and MongoDB snapshot | Use Core Store investigation_plan and observation_action with the actual mode and observed response. | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::stale_turn_tests::settlement::unclear_send::stale_turn_unclear_send_ends_on_proof_while_its_stop_waits
    async fn investigate(
        &mut self,
        candidate: &Candidate,
        check: TurnCheck,
        reading: &mut TurnReading,
        stop: Instant,
    ) -> Result<CheckEnd, &'static str> {
        let mode = check_mode(check);
        let plan = investigation_plan(mode, false);
        let now = self.now;
        let observation = tokio::time::timeout_at(stop, async {
            if plan.for_terminal {
                self.store
                    .observe_for_terminal(candidate, now, reading)
                    .await
            } else {
                self.store.observe(candidate, now, reading).await
            }
        })
        .await
        .map_err(|_| OBSERVATION_TIMEOUT)?
        .map_err(|error| error.outcome())?;
        let (target, age, mut evidence) =
            match observation_action(ObservationUse::Investigate, turn_observation(observation)) {
                ObservationAction::Open => {
                    tracing::info!(
                        command_id = %candidate.command,
                        reason = "progressing",
                        "Stale turn reconciliation decision"
                    );
                    outcome("progressing");
                    return Ok(CheckEnd::Open);
                }
                ObservationAction::Hold(reason) => return Err(reason),
                ObservationAction::Continue(quiet) => quiet,
            };
        evidence.prewrite_only = investigation_plan(mode, evidence.prewrite_only).prewrite_only;
        self.oldest = self.oldest.max(Some(age));
        tokio::time::timeout_at(
            stop,
            self.try_terminal(candidate, now, target, evidence, reading, |runtime| {
                plan.for_terminal.then_some(())?;
                self.terminal_adapter.as_ref()?.stale_turn_producer(runtime)
            }),
        )
        .await
        .map_err(|_| TERMINAL_TIMEOUT)??;
        outcome("terminal_recorded");
        Ok(CheckEnd::Settled)
    }

    // formal: blocked — Run the terminal check under the local ownership guard. | Layer 2 ownership | A missing owner or expired guard keeps the existing outward reason. The owned check is decided by the Core Store terminal rules. | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::stale_turn_tests::settlement::unclear_send::stale_turn_unclear_send_ends_on_proof_while_its_stop_waits
    async fn try_terminal<'producer>(
        &self,
        candidate: &Candidate,
        now: DateTime,
        target: super::LiveAgentTarget,
        evidence: Box<QuietTurn>,
        reading: &mut TurnReading,
        producer_for: impl FnOnce(&RuntimeHandle) -> Option<&'producer dyn StaleTurnProducer>,
    ) -> Result<(), &'static str> {
        let authority = self
            .ownership
            .local(&target.agent_id)
            .await
            .ok_or("owner_elsewhere")?;
        authority
            .run(self.try_terminal_owned(
                candidate,
                now,
                target,
                evidence,
                reading,
                &authority,
                producer_for,
            ))
            .await
            .map_err(|_| "owner_changed")?
    }

    #[allow(clippy::too_many_arguments)]
    // formal: blocked — Carry out the ordered producer, snapshot and recorder effects under the local owner. | MongoDB, runtime producer and registry | Core Store terminal_action, decline_action, observation_action, proof_valid and terminal_fence choose the route from the original observations. | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::stale_turn_tests::settlement::unclear_send::stale_turn_proof_cannot_settle_after_its_recorder_detaches
    async fn try_terminal_owned<'producer>(
        &self,
        candidate: &Candidate,
        now: DateTime,
        target: super::LiveAgentTarget,
        evidence: Box<QuietTurn>,
        reading: &mut TurnReading,
        authority: &Authority,
        producer_for: impl FnOnce(&RuntimeHandle) -> Option<&'producer dyn StaleTurnProducer>,
    ) -> Result<(), &'static str> {
        terminal_fence(TurnFence::Recorder(
            self.registry
                .owned_target_is_recording(&target, &authority.token),
        ))?;
        let expected = StaleTurnSettlement::receipt_target(
            &evidence.snapshot,
            &evidence.parent,
            &evidence.command,
            &authority.token,
        )
        .map_err(|_| "terminal_evidence_unavailable")?;
        let stop_key = stop_operation_key(&evidence.command)?;
        let producer = producer_for(&expected.runtime).ok_or("producer_seal_unavailable")?;
        let mut declined = None;
        if decline_action(DeclineCheck::Stream {
            stop_requested: candidate.interrupt.is_some(),
            has_stream: expected.stream_id.is_some(),
        }) == DeclineAction::ReadClock
        {
            let may_ask_now = StaleTurnSettlement::may_ask_now(
                &evidence.snapshot.agent,
                &evidence.command,
                &layer2_core::now_rfc3339(),
            );
            let empty = evidence
                .snapshot
                .checkpoint
                .as_ref()
                .map(|checkpoint| checkpoint.assembly.is_empty());
            if decline_action(DeclineCheck::Assembly { may_ask_now, empty }) == DeclineAction::Ask {
                let request = StaleTurnStopRequest {
                    rt_op_id: stop_key.to_string(),
                    target: expected.clone(),
                };
                declined = Some(producer_reply(
                    producer.decline_unwritten(&request, MAX_SEAL_BYTES).await,
                ));
            }
        }
        let mut action = terminal_action(TerminalAnswer::Decline {
            answer: declined,
            prewrite_only: evidence.prewrite_only,
        });
        if matches!(action, TerminalAction::ReadSeal) {
            let answer = producer
                .observe_stale_turn_seal(&expected, MAX_SEAL_BYTES)
                .await;
            let empty = evidence
                .snapshot
                .checkpoint
                .as_ref()
                .map(|checkpoint| checkpoint.assembly.is_empty());
            action = terminal_action(TerminalAnswer::Seal {
                answer: producer_reply(answer),
                empty,
            });
        }
        let (kind, producer_evidence) = match action {
            TerminalAction::UseProof { kind, value } => (kind, value),
            TerminalAction::Hold(reason) => return Err(reason),
            TerminalAction::RefreshForStop => {
                let fresh = self
                    .store
                    .observe_for_terminal(candidate, now, reading)
                    .await
                    .map_err(|error| error.outcome())?;
                let (current, _, evidence) = match observation_action(
                    ObservationUse::ConfirmStop,
                    turn_observation(fresh),
                ) {
                    ObservationAction::Continue(quiet) => quiet,
                    ObservationAction::Hold(reason) => return Err(reason),
                    ObservationAction::Open => return Err("identity_changed"),
                };
                let confirmed = StaleTurnSettlement::target(
                    &evidence.snapshot,
                    &evidence.parent,
                    &evidence.command,
                    &authority.token,
                )
                .map_err(|_| "terminal_evidence_unavailable")?;
                terminal_fence(TurnFence::Targets {
                    same_turn: current == target,
                    same_receipt: confirmed == expected,
                })?;
                terminal_fence(TurnFence::StopKey(
                    stop_operation_key(&evidence.command)? == stop_key,
                ))?;
                terminal_fence(TurnFence::Recorder(
                    self.registry
                        .owned_target_is_recording(&target, &authority.token),
                ))?;
                let request = StaleTurnStopRequest {
                    rt_op_id: stop_key.to_string(),
                    target: confirmed,
                };
                let TerminalAction::Hold(reason) = terminal_action::<()>(TerminalAnswer::Stop(
                    producer_reply(producer.request_stale_turn_stop(&request).await),
                )) else {
                    return Err("producer_seal_unconfirmed");
                };
                return Err(reason);
            }
            TerminalAction::ReadSeal => return Err("producer_seal_unconfirmed"),
        };
        let seal = producer_evidence.seal;
        if !proof_valid(ProofCheck::Identity {
            kind,
            matches_unwritten: seal.matches_unwritten(&expected),
            matches_admitted_stop: seal.matches_admitted_stop(&expected, stop_key.as_str()),
            our_stop_key: seal.stop_receipt_id == stop_key.as_str(),
        }) {
            return Err("producer_seal_unconfirmed");
        }
        let seal_bytes = serde_json::to_vec(&seal)
            .map_err(|_| "producer_seal_unconfirmed")?
            .len();
        if !proof_valid(ProofCheck::Size {
            bytes_read: producer_evidence.bytes_read,
            encoded_bytes: seal_bytes,
            limit: MAX_SEAL_BYTES,
        }) {
            return Err("producer_seal_unconfirmed");
        }
        // Read a new majority snapshot after the probe. Only the attached
        // recorder can drain retained frames and advance this checkpoint.
        let fresh = self
            .store
            .observe_for_terminal(candidate, now, reading)
            .await
            .map_err(|error| error.outcome())?;
        let (current, _, evidence) =
            match observation_action(ObservationUse::ConfirmSettlement, turn_observation(fresh)) {
                ObservationAction::Continue(quiet) => quiet,
                ObservationAction::Hold(reason) => return Err(reason),
                ObservationAction::Open => return Err("progressing"),
            };
        terminal_fence(TurnFence::SettlementTarget(current == target))?;
        terminal_fence(TurnFence::StopKey(
            stop_operation_key(&evidence.command)? == stop_key,
        ))?;
        terminal_fence(TurnFence::Recorder(
            self.registry
                .owned_target_is_recording(&target, &authority.token),
        ))?;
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
        Box::pin(self.store.settle(&settlement, reading))
            .await
            .map_err(|error| settlement_hold(matches!(error, SandboxStoreError::Conflict)))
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

// formal: no decision — Carry each Layer 2 check mode under the same Core Store tag.
fn check_mode(check: TurnCheck) -> CheckMode {
    match check {
        TurnCheck::Observe => CheckMode::Observe,
        TurnCheck::Ask => CheckMode::Ask,
        TurnCheck::Stop => CheckMode::Stop,
    }
}

// formal: no decision — Carry the exact observation and its payload to Core Store.
fn turn_observation(
    observation: Observation,
) -> TurnObservation<'static, (super::LiveAgentTarget, u64, Box<QuietTurn>)> {
    match observation {
        Observation::Progressing => TurnObservation::Progressing,
        Observation::Hold(reason) => TurnObservation::Hold(reason),
        Observation::Quiet {
            target,
            age,
            evidence,
        } => TurnObservation::Quiet((target, age, evidence)),
    }
}

// formal: no decision — Translate each provider refusal by its tag and leave the successful value intact.
fn producer_reply<T>(reply: Result<T, StaleTurnHold>) -> Result<T, ProducerRefusal> {
    reply.map_err(|reason| match reason {
        StaleTurnHold::Unsupported => ProducerRefusal::Unsupported,
        StaleTurnHold::CanonicalResult => ProducerRefusal::CanonicalResult,
        StaleTurnHold::Unconfirmed => ProducerRefusal::Unconfirmed,
    })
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
