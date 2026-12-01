use std::collections::{BTreeMap, BTreeSet};

use super::metrics::{
    equal_capacity_cpu_balance, healthy_http, mean_commit_start, nearest_rank_p95, AttemptCounts,
    HttpAttempt, Series, Window,
};
use super::{present, ready_replicas, require, CheckError, Checked, Process, MIN_REPLICAS, SECOND};

pub(crate) const CLIENTS: usize = 50;
pub(crate) const DURATION_NS: u64 = 900 * SECOND;
const MIN_ATTEMPTS: usize = 100;

pub(super) mod recorded;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Population {
    WarmStandard,
    WarmDesktop,
    ColdStandard,
    WorkspaceCreateEmpty,
    WorkspaceDeleteActive,
    WorkspaceDeletePaused,
    AgentStart,
    TurnAdmit,
    TurnInterrupt,
    AgentStop,
    AgentRestart,
    AgentDelete,
    PauseManual,
    PauseIdle,
    ReviveManual,
    ReviveMessage,
    UpdateActive,
    UpdatePausedReviveLeg,
    UpdatePausedUpdateLeg,
    RetireApi,
    RetireFull,
}

impl Population {
    fn for_operation(name: &str) -> Checked<&'static [Self]> {
        use Population::*;
        Ok(match name {
            "warm_standard" => &[WarmStandard],
            "warm_desktop" => &[WarmDesktop],
            "cold_standard" => &[ColdStandard],
            "workspace_create_empty" => &[WorkspaceCreateEmpty],
            "workspace_create_small_repo" => &[],
            "workspace_delete_active" => &[WorkspaceDeleteActive],
            "workspace_delete_paused" => &[WorkspaceDeletePaused],
            "agent_start" => &[AgentStart],
            "turn_admit" => &[TurnAdmit],
            "turn_interrupt" => &[TurnInterrupt],
            "agent_stop" => &[AgentStop],
            "agent_restart" => &[AgentRestart],
            "agent_delete" => &[AgentDelete],
            "pause_manual" => &[PauseManual],
            "pause_idle" => &[PauseIdle],
            "revive_manual" => &[ReviveManual],
            "revive_message" => &[ReviveMessage],
            "update_active" => &[UpdateActive],
            "update_paused" => &[UpdatePausedReviveLeg, UpdatePausedUpdateLeg],
            "retire_active" => &[RetireApi, RetireFull],
            _ => return Err(CheckError::Failed("unknown_mixed_operation")),
        })
    }

    fn measurement(self) -> &'static str {
        match self {
            Self::UpdatePausedReviveLeg => "revive_leg",
            Self::UpdatePausedUpdateLeg => "update_leg",
            Self::RetireApi => "api",
            Self::RetireFull => "full",
            _ => "e2e",
        }
    }

    fn endpoint_keys(self) -> (&'static str, &'static str) {
        match self {
            Self::PauseIdle => ("idle_eligibility_admitted", "observed_terminal"),
            Self::UpdatePausedReviveLeg => ("original_resume_admitted", "original_active"),
            Self::UpdatePausedUpdateLeg => ("update_admitted", "observed_terminal"),
            Self::RetireApi => ("dispatch", "retiring_received"),
            _ => ("dispatch", "observed_terminal"),
        }
    }
}

pub(crate) const P95_LIMITS_MS: [(Population, u64); 21] = [
    (Population::WarmStandard, 4_000),
    (Population::WarmDesktop, 4_000),
    (Population::ColdStandard, 35_000),
    (Population::WorkspaceCreateEmpty, 2_000),
    (Population::WorkspaceDeleteActive, 1_500),
    (Population::WorkspaceDeletePaused, 80),
    (Population::AgentStart, 3_000),
    (Population::TurnAdmit, 40),
    (Population::TurnInterrupt, 1_500),
    (Population::AgentStop, 2_000),
    (Population::AgentRestart, 3_500),
    (Population::AgentDelete, 2_000),
    (Population::PauseManual, 4_000),
    (Population::PauseIdle, 4_000),
    (Population::ReviveManual, 10_000),
    (Population::ReviveMessage, 10_000),
    (Population::UpdateActive, 30_000),
    (Population::UpdatePausedReviveLeg, 10_000),
    (Population::UpdatePausedUpdateLeg, 30_000),
    (Population::RetireApi, 50),
    (Population::RetireFull, 25_000),
];

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct SlaSample<'a> {
    pub(crate) population: Population,
    pub(crate) subject: &'a str,
    pub(crate) upper_elapsed_ns: Option<u64>,
    pub(crate) failed: bool,
}

pub(crate) fn mixed_populations(samples: &[SlaSample<'_>]) -> Checked<()> {
    let mut populations: BTreeMap<_, BTreeMap<_, _>> = BTreeMap::new();
    for sample in samples {
        require(!sample.subject.is_empty(), "missing_mixed_sla_subject")?;
        let subjects = populations.entry(sample.population).or_default();
        require(
            subjects.insert(sample.subject, sample).is_none(),
            "duplicate_mixed_sla_subject",
        )?;
    }
    for (population, limit_ms) in P95_LIMITS_MS {
        let observations = present(populations.get(&population), "missing_mixed_sla_population")?;
        require(
            observations.values().all(|sample| !sample.failed),
            "failed_mixed_sla_attempt",
        )?;
        let durations = observations
            .values()
            .map(|sample| present(sample.upper_elapsed_ns, "missing_mixed_sla_observation"))
            .collect::<Checked<Vec<_>>>()?;
        if durations.len() < MIN_ATTEMPTS {
            return Err(CheckError::Blocked("incomplete_mixed_sla_population"));
        }
        let p95 = present(nearest_rank_p95(&durations), "missing_mixed_sla_population")?;
        require(p95 <= limit_ms * 1_000_000, "mixed_sla_p95")?;
    }
    Ok(())
}

#[derive(Eq, PartialEq)]
pub(crate) struct ClientAttempt<'a> {
    pub(crate) id: &'a str,
    pub(crate) started_ns: u64,
    pub(crate) finished_ns: u64,
    pub(crate) serving_process: Process<'a>,
    pub(crate) request: HttpAttempt,
    pub(crate) synchronously_forwarded: bool,
}

pub(crate) struct Client<'a> {
    pub(crate) id: &'a str,
    pub(crate) attempts: &'a [ClientAttempt<'a>],
}

pub(crate) struct ReplicaMetrics<'a> {
    pub(crate) cpu_time: Series<'a>,
    pub(crate) approved_cpu_millicores: u32,
    pub(crate) cas_attempts: Series<'a>,
    pub(crate) cas_conflicts: Series<'a>,
    pub(crate) relay_attempts: Series<'a>,
    pub(crate) relay_failures: Series<'a>,
}

#[derive(Clone, Copy, Debug, Ord, PartialOrd, Eq, PartialEq)]
pub(crate) enum Worker {
    Sandbox,
    Workspace,
    Agent,
    Command,
}

impl Worker {
    fn from_name(name: &str) -> Checked<Self> {
        match name {
            "sandbox" => Ok(Self::Sandbox),
            "workspace" => Ok(Self::Workspace),
            "agent" => Ok(Self::Agent),
            "command" => Ok(Self::Command),
            _ => Err(CheckError::Failed("unknown_mixed_worker")),
        }
    }
}

pub(crate) struct WorkerQuery<'a> {
    pub(crate) worker: Worker,
    pub(crate) process: Process<'a>,
    pub(crate) owned_shards: &'a [u16],
    pub(crate) predicate_shards: &'a [u16],
    pub(crate) result_shards: &'a [u16],
    pub(crate) predicate_before_pagination: bool,
}

pub(crate) struct Evidence<'a> {
    pub(crate) window: Window,
    pub(crate) metric_duration_ns: u64,
    pub(crate) max_gap_ns: u64,
    pub(crate) ready: &'a [Process<'a>],
    pub(crate) clients: &'a [Client<'a>],
    pub(crate) replicas: &'a [ReplicaMetrics<'a>],
    pub(crate) cpu_basis_approved: bool,
    pub(crate) cas_numerator_approved: bool,
    pub(crate) commit_to_work_start_ns: &'a [u64],
    pub(crate) worker_queries: &'a [WorkerQuery<'a>],
    /// Base and supplemental equivalent mixed-load populations are combined here.
    pub(crate) samples: &'a [SlaSample<'a>],
}

pub(super) fn validate(evidence: Evidence<'_>) -> Checked<()> {
    validate_non_metric(&evidence)?;
    validate_replica_metrics(&evidence)?;
    mixed_populations(evidence.samples)
}

pub(super) fn validate_non_metric(evidence: &Evidence<'_>) -> Checked<()> {
    evidence.window.validate()?;
    ready_replicas(evidence.ready, MIN_REPLICAS)?;
    require(
        evidence.window.lower_ns >= DURATION_NS,
        "mixed_window_duration",
    )?;
    if !evidence.cpu_basis_approved || !evidence.cas_numerator_approved {
        return Err(CheckError::Blocked("missing_mixed_metric_policy"));
    }
    require(
        (evidence.window.lower_ns..=evidence.window.upper_ns)
            .contains(&evidence.metric_duration_ns),
        "mixed_metric_window_mismatch",
    )?;
    validate_clients(
        evidence.clients,
        evidence.ready,
        evidence.metric_duration_ns,
        evidence.max_gap_ns,
    )?;
    validate_worker_scope(evidence.worker_queries, evidence.ready)?;
    mean_commit_start(evidence.commit_to_work_start_ns)?;
    Ok(())
}

fn validate_clients(
    clients: &[Client<'_>],
    ready: &[Process<'_>],
    duration_ns: u64,
    max_gap_ns: u64,
) -> Checked<()> {
    if clients.len() != CLIENTS || max_gap_ns == 0 {
        return Err(CheckError::Blocked("incomplete_mixed_client_inventory"));
    }
    let mut client_ids = BTreeSet::new();
    let mut attempts = BTreeSet::new();
    let mut http = Vec::new();
    let mut local = 0_u128;
    for client in clients {
        require(
            !client.id.is_empty() && client_ids.insert(client.id),
            "duplicate_mixed_client",
        )?;
        let mut cursor = 0;
        for attempt in client.attempts {
            require(
                !attempt.id.is_empty()
                    && attempts.insert(attempt.id)
                    && ready.contains(&attempt.serving_process)
                    && attempt.started_ns >= cursor
                    && attempt.started_ns < attempt.finished_ns
                    && attempt.finished_ns <= duration_ns,
                "invalid_mixed_attempt_identity_or_order",
            )?;
            if attempt.started_ns - cursor > max_gap_ns {
                return Err(CheckError::Blocked("mixed_client_window_gap"));
            }
            cursor = attempt.finished_ns;
            http.push(attempt.request);
            local += u128::from(!attempt.synchronously_forwarded);
        }
        if client.attempts.is_empty() || duration_ns - cursor > max_gap_ns {
            return Err(CheckError::Blocked("mixed_client_window_gap"));
        }
    }
    healthy_http(&http)?;
    require(
        100 * local >= 90 * http.len() as u128,
        "synchronous_forwarding_fraction",
    )
}

fn validate_replica_metrics(evidence: &Evidence<'_>) -> Checked<()> {
    let capacity = present(evidence.replicas.first(), "missing_mixed_replica_metrics")?
        .approved_cpu_millicores;
    let mut covered = BTreeSet::new();
    let mut cpu = Vec::new();
    let (mut cas_attempts, mut cas_conflicts, mut relay_attempts, mut relay_failures) =
        (0_u64, 0_u64, 0_u64, 0_u64);
    for replica in evidence.replicas {
        let process = replica.cpu_time.process;
        require(
            evidence.ready.contains(&process) && covered.insert(process),
            "mixed_replica_metric_identity",
        )?;
        if capacity == 0 || replica.approved_cpu_millicores != capacity {
            return Err(CheckError::Blocked("no_common_approved_cpu_basis"));
        }
        let counter = |series: &Series<'_>| {
            require(
                series.process == process,
                "mixed_counter_incarnation_mismatch",
            )?;
            series.counter_delta(evidence.metric_duration_ns, evidence.max_gap_ns)
        };
        cpu.push(counter(&replica.cpu_time)?);
        let attempted = counter(&replica.cas_attempts)?;
        let conflicts = counter(&replica.cas_conflicts)?;
        let relayed = counter(&replica.relay_attempts)?;
        let failed = counter(&replica.relay_failures)?;
        require(
            conflicts <= attempted && failed <= relayed,
            "replica_counter_denominator",
        )?;
        let sum =
            |total: u64, value: u64| present(total.checked_add(value), "mixed_counter_overflow");
        cas_attempts = sum(cas_attempts, attempted)?;
        cas_conflicts = sum(cas_conflicts, conflicts)?;
        relay_attempts = sum(relay_attempts, relayed)?;
        relay_failures = sum(relay_failures, failed)?;
    }
    if covered.len() != evidence.ready.len() {
        return Err(CheckError::Blocked("missing_mixed_replica_metrics"));
    }
    AttemptCounts {
        attempts: cas_attempts,
        failures: cas_conflicts,
    }
    .cas()?;
    AttemptCounts {
        attempts: relay_attempts,
        failures: relay_failures,
    }
    .relay()?;
    equal_capacity_cpu_balance(&cpu)
}

fn validate_worker_scope(queries: &[WorkerQuery<'_>], ready: &[Process<'_>]) -> Checked<()> {
    let mut kinds = BTreeSet::new();
    for query in queries {
        let owned: BTreeSet<_> = query.owned_shards.iter().copied().collect();
        let predicate: BTreeSet<_> = query.predicate_shards.iter().copied().collect();
        require(
            ready.contains(&query.process)
                && query.predicate_before_pagination
                && !owned.is_empty()
                && owned.iter().all(|&shard| shard < 1024)
                && owned.len() == query.owned_shards.len()
                && predicate.len() == query.predicate_shards.len()
                && owned == predicate
                && query
                    .result_shards
                    .iter()
                    .all(|shard| owned.contains(shard)),
            "worker_query_outside_confirmed_shards",
        )?;
        kinds.insert(query.worker);
    }
    if kinds.len() != 4 {
        return Err(CheckError::Blocked("missing_worker_query_scope"));
    }
    Ok(())
}
