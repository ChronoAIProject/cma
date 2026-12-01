use std::collections::{BTreeMap, BTreeSet};

use super::super::{
    imported::elapsed_between, metrics::healthy_http, present, recorded as source, require,
    CheckError, Checked, Process,
};
use super::{
    mixed_populations, validate_clients, validate_worker_scope, Client, ClientAttempt, Evidence,
    Population, SlaSample, Worker, WorkerQuery, DURATION_NS,
};
use crate::alv2::types::{Clock, Domain, Measure, OperationResult, Source, Stage};

const MONGO: &[Source] = &[Source::MongoMajority];
const OPERATOR: &[Source] = &[Source::Operator, Source::K8sOperator];

pub(in crate::alv2::multireplica) struct Trial<'a> {
    clients: BTreeMap<&'a str, Vec<ClientAttempt<'a>>>,
    commits: Vec<u64>,
    queries: Vec<Query<'a>>,
    samples: Vec<SlaSample<'a>>,
    operation_ids: BTreeSet<&'a str>,
    attempts: BTreeSet<&'a str>,
}

#[derive(Debug, Eq, PartialEq)]
struct Query<'a> {
    worker: Worker,
    process: Process<'a>,
    owned: Vec<u16>,
    predicate: Vec<u16>,
    found: Vec<u16>,
    epoch: u64,
    predicate_before_pagination: bool,
}

pub(in crate::alv2::multireplica) fn ready_processes(
    sample: &crate::alv2::types::Sample,
) -> Checked<Vec<Process<'_>>> {
    let ids = source::ids(source::fact(&sample.facts, "ready_process_ids", OPERATOR)?)?;
    let mut ready = Vec::new();
    for process in ids {
        let subject = present(
            sample.subjects.iter().find(|subject| {
                subject.resource_ref.as_str() == process
                    && subject.role == crate::alv2::types::SubjectRole::Control
            }),
            "missing_mixed_ready_subject",
        )?;
        let observed = source::observation(sample, subject)?;
        ready.push(Process {
            replica: source::id(source::fact(&observed.facts, "replica_id", OPERATOR)?)?,
            incarnation: process,
        });
    }
    super::super::ready_replicas(&ready, super::super::MIN_REPLICAS)?;
    Ok(ready)
}

pub(in crate::alv2::multireplica) fn observe<'a>(
    result: &'a OperationResult,
    clocks: &[Clock],
    window: &Measure,
    ready: &[Process<'_>],
    expected_gap_ns: u64,
) -> Checked<Trial<'a>> {
    let sample = &result.sample;
    let window_bounds = elapsed_between(&window.start.at, &window.end.at, clocks)?;
    let clients_planned = source::fact(&sample.facts, "planned_client_ids", OPERATOR)?;
    let attempts_planned = source::fact(&sample.facts, "planned_attempt_ids", &[Source::Operator])?;
    elapsed_between(&clients_planned.witness.at, &window.start.at, clocks)?;
    elapsed_between(&attempts_planned.witness.at, &window.start.at, clocks)?;
    let expected_clients = source::ids(clients_planned)?;
    require(
        window_bounds.lower_ns >= DURATION_NS,
        "mixed_window_duration",
    )?;
    let metric_duration_ns = u64::try_from(window.value.get())
        .map_err(|_| CheckError::Failed("mixed_window_duration"))?;
    let mut trial = Trial {
        clients: BTreeMap::new(),
        commits: Vec::new(),
        queries: Vec::new(),
        samples: Vec::new(),
        operation_ids: BTreeSet::new(),
        attempts: BTreeSet::new(),
    };
    let mut measured_subjects = BTreeSet::new();
    for (attempt_id, attempt) in source::completed_attempts(sample)? {
        let subject = source::subject(sample, attempt.subject_ref.as_str())?;
        let observation = source::observation(sample, subject)?;
        let runner = &[Source::Runner];
        let process = Process {
            replica: present(attempt.replica_ref.as_ref(), "missing_serving_replica")?.as_str(),
            incarnation: source::id(source::fact(
                &observation.facts,
                "serving_process",
                OPERATOR,
            )?)?,
        };
        require(
            ready.contains(&process),
            "mixed_serving_process_disagreement",
        )?;
        let finished = present(attempt.finished.as_ref(), "missing_mixed_attempt_finish")?;
        source::in_window(&window.start.at, &window.end.at, &attempt.dispatch, clocks)?;
        source::in_window(&window.start.at, &window.end.at, finished, clocks)?;
        let http = source::http(attempt)?;
        healthy_http(&[http])?;
        let client = source::id(source::fact(&observation.facts, "client_id", runner)?)?;
        let forwarded = source::boolean(source::fact(
            &observation.facts,
            "synchronously_forwarded",
            MONGO,
        )?)?;
        let operation = present(
            subject.operation_ref.as_ref(),
            "missing_mixed_operation_identity",
        )?;
        require(
            measured_subjects.insert(subject.subject_ref.as_str())
                && trial.operation_ids.insert(operation.as_str())
                && attempt.request_sha256.is_some()
                && attempt.request_sha256 == subject.original_request_sha256
                && attempt.receipt_sha256.is_some()
                && matches!(
                    http.outcome,
                    super::super::metrics::HttpOutcome::Response(200..=299)
                ),
            "mixed_attempt_operation_identity",
        )?;
        trial.attempts.insert(attempt_id);
        let start = elapsed_between(&window.start.at, &attempt.dispatch, clocks)?;
        let end = elapsed_between(&window.start.at, finished, clocks)?;
        // Client-worker idle gaps use the conservative outside edges.
        trial
            .clients
            .entry(client)
            .or_default()
            .push(ClientAttempt {
                id: attempt_id,
                started_ns: start.upper_ns,
                finished_ns: end.lower_ns,
                serving_process: process,
                request: http,
                synchronously_forwarded: forwarded,
            });
        let terminal = source::reconciliation(result, subject, Domain::M, Stage::Settled)?;
        require(
            source::id(source::fact(&terminal.facts, "operation_id", MONGO)?)?
                == operation.as_str()
                && source::id(source::fact(&terminal.facts, "operation_outcome", MONGO)?)?
                    == "completed",
            "failed_mixed_sla_attempt",
        )?;
        let operation_kind =
            source::id(source::fact(&observation.facts, "operation_kind", MONGO)?)?;
        for population in Population::for_operation(operation_kind)? {
            let (start_key, end_key) = population.endpoint_keys();
            let measure = present(
                observation.measurements.get(population.measurement()),
                "missing_mixed_sla_observation",
            )?;
            let start_event = source::event(
                &observation.events,
                start_key,
                &[Source::Runner, Source::MongoMajority],
            )?;
            let end_event = source::event(
                &observation.events,
                end_key,
                &[
                    Source::Runner,
                    Source::MongoMajority,
                    Source::K8sOperator,
                    Source::Runtime,
                ],
            )?;
            require(
                measure.start == *start_event
                    && measure.end == *end_event
                    && (start_key != "dispatch" || measure.start.at == attempt.dispatch),
                "mixed_sla_attempt_stamp_disagreement",
            )?;
            source::in_window(&attempt.dispatch, &window.end.at, &measure.start.at, clocks)?;
            source::in_window(&measure.start.at, &window.end.at, &measure.end.at, clocks)?;
            trial.samples.push(SlaSample {
                population: *population,
                subject: subject.subject_ref.as_str(),
                upper_elapsed_ns: Some(
                    elapsed_between(&measure.start.at, &measure.end.at, clocks)?.upper_ns,
                ),
                failed: false,
            });
        }
        let commit = source::event(&observation.events, "confirmed_commit", MONGO)?;
        let started = source::event(
            &observation.events,
            "worker_started",
            &[Source::ServiceMetrics],
        )?;
        source::in_window(&attempt.dispatch, &window.end.at, &commit.at, clocks)?;
        source::in_window(&commit.at, &window.end.at, &started.at, clocks)?;
        trial
            .commits
            .push(elapsed_between(&commit.at, &started.at, clocks)?.upper_ns);
    }
    let declared: BTreeSet<_> = sample
        .subjects
        .iter()
        .filter(|subject| subject.role == crate::alv2::types::SubjectRole::AffectedOperation)
        .map(|subject| subject.subject_ref.as_str())
        .collect();
    require(
        declared == measured_subjects,
        "mixed_operation_census_disagreement",
    )?;
    for subject in &sample.subjects {
        let observation = source::observation(sample, subject)?;
        if observation.events.contains_key("worker_query") {
            let observed = source::event(&observation.events, "worker_query", MONGO)?;
            let assignment = source::reconciliation(result, subject, Domain::M, Stage::Before)?;
            let query = source::reconciliation(result, subject, Domain::M, Stage::Settled)?;
            let confirmed =
                source::event(&observation.events, "shard_assignment_confirmed", MONGO)?;
            let valid_through =
                source::event(&observation.events, "shard_assignment_readback", MONGO)?;
            source::in_window(&window.start.at, &window.end.at, &observed.at, clocks)?;
            source::in_window(&confirmed.at, &valid_through.at, &observed.at, clocks)?;
            require(
                assignment.witness.at == confirmed.at
                    && query.witness.at == observed.at
                    && source::count(source::fact(&assignment.facts, "assignment_epoch", MONGO)?)?
                        == source::count(source::fact(&query.facts, "assignment_epoch", MONGO)?)?,
                "worker_query_assignment_stamp_or_epoch",
            )?;
            let numbers = |record: &crate::alv2::types::Reconcile, key: &str| {
                source::numbers(source::fact(&record.facts, key, MONGO)?)?
                    .into_iter()
                    .map(|slot| {
                        u16::try_from(slot)
                            .map_err(|_| CheckError::Failed("worker_query_shard_range"))
                    })
                    .collect::<Checked<Vec<_>>>()
            };
            let owner = |record: &'a crate::alv2::types::Reconcile| -> Checked<Process<'a>> {
                Ok(Process {
                    replica: source::id(source::fact(&record.facts, "replica_id", MONGO)?)?,
                    incarnation: source::id(source::fact(&record.facts, "process_id", MONGO)?)?,
                })
            };
            let process = owner(assignment)?;
            require(process == owner(query)?, "worker_query_assignment_owner")?;
            let readback = source::reconciliation(result, subject, Domain::M, Stage::Followup)?;
            require(
                readback.witness.at == valid_through.at
                    && owner(readback)? == process
                    && source::count(source::fact(&readback.facts, "assignment_epoch", MONGO)?)?
                        == source::count(source::fact(
                            &assignment.facts,
                            "assignment_epoch",
                            MONGO,
                        )?)?
                    && numbers(readback, "owned_shards")? == numbers(assignment, "owned_shards")?,
                "worker_query_assignment_readback_disagreement",
            )?;
            trial.queries.push(Query {
                worker: Worker::from_name(source::id(source::fact(
                    &query.facts,
                    "worker_kind",
                    MONGO,
                )?)?)?,
                process,
                owned: numbers(assignment, "owned_shards")?,
                predicate: numbers(query, "predicate_shards")?,
                found: numbers(query, "result_shards")?,
                epoch: source::count(source::fact(&assignment.facts, "assignment_epoch", MONGO)?)?,
                predicate_before_pagination: source::boolean(source::fact(
                    &query.facts,
                    "predicate_before_pagination",
                    MONGO,
                )?)?,
            });
        }
    }
    require(
        trial.clients.keys().copied().collect::<BTreeSet<_>>() == expected_clients,
        "mixed_client_plan_disagreement",
    )?;
    for attempts in trial.clients.values_mut() {
        attempts.sort_unstable_by_key(|attempt| attempt.started_ns);
    }
    let clients: Vec<_> = trial
        .clients
        .iter()
        .map(|(id, attempts)| Client { id, attempts })
        .collect();
    let queries: Vec<_> = trial
        .queries
        .iter()
        .map(|query| WorkerQuery {
            worker: query.worker,
            process: query.process,
            owned_shards: &query.owned,
            predicate_shards: &query.predicate,
            result_shards: &query.found,
            predicate_before_pagination: query.predicate_before_pagination,
        })
        .collect();
    validate_clients(&clients, ready, metric_duration_ns, expected_gap_ns)?;
    validate_worker_scope(&queries, ready)?;
    let mut owners = BTreeMap::new();
    for query in &trial.queries {
        for &shard in &query.owned {
            let prior = owners.insert((query.epoch, shard), query.process);
            require(
                prior.is_none_or(|prior| prior == query.process),
                "multiple_confirmed_shard_owners",
            )?;
        }
    }
    super::mean_commit_start(&trial.commits)?;
    Ok(trial)
}

pub(in crate::alv2::multireplica) fn match_projection(
    trial: &Trial<'_>,
    claimed: &Evidence<'_>,
) -> Checked<()> {
    let clients: BTreeMap<_, _> = claimed
        .clients
        .iter()
        .map(|client| (client.id, client.attempts))
        .collect();
    require(
        clients.len() == claimed.clients.len()
            && clients.len() == trial.clients.len()
            && trial
                .clients
                .iter()
                .all(|(id, attempts)| clients.get(id) == Some(&attempts.as_slice())),
        "projected_mixed_attempts_disagree_with_source",
    )?;
    let mut commits = claimed.commit_to_work_start_ns.to_vec();
    let mut witnessed = trial.commits.clone();
    commits.sort_unstable();
    witnessed.sort_unstable();
    require(
        commits == witnessed,
        "projected_commit_timing_disagrees_with_source",
    )?;
    require(
        claimed.worker_queries.len() == trial.queries.len()
            && claimed
                .worker_queries
                .iter()
                .zip(&trial.queries)
                .all(|(claim, actual)| {
                    claim.worker == actual.worker
                        && claim.process == actual.process
                        && claim.owned_shards == actual.owned
                        && claim.predicate_shards == actual.predicate
                        && claim.result_shards == actual.found
                        && claim.predicate_before_pagination == actual.predicate_before_pagination
                }),
        "projected_worker_queries_disagree_with_source",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_projected_duration_requires_a_measured_attempt() {
        let measured = SlaSample {
            population: Population::WarmStandard,
            subject: "measured",
            upper_elapsed_ns: Some(1_000_000),
            failed: false,
        };
        let trial = Trial {
            clients: BTreeMap::new(),
            commits: vec![],
            queries: vec![],
            samples: vec![measured],
            operation_ids: BTreeSet::from(["actual-operation"]),
            attempts: BTreeSet::from(["actual-attempt"]),
        };
        let invented = SlaSample {
            subject: "absent",
            ..measured
        };
        assert_eq!(
            validate_populations(&[trial], &[invented]),
            Err(CheckError::Blocked("mixed_sla_without_measured_attempt"))
        );
    }

    #[test]
    fn a_query_cannot_use_a_shard_owned_by_a_different_process() {
        let process = Process {
            replica: "replica",
            incarnation: "incarnation",
        };
        let query = WorkerQuery {
            worker: Worker::Agent,
            process,
            owned_shards: &[3],
            predicate_shards: &[7],
            result_shards: &[7],
            predicate_before_pagination: true,
        };
        assert_eq!(
            validate_worker_scope(&[query], &[process]),
            Err(CheckError::Failed("worker_query_outside_confirmed_shards"))
        );
    }
}

pub(in crate::alv2::multireplica) fn validate_populations(
    trials: &[Trial<'_>],
    claimed: &[SlaSample<'_>],
) -> Checked<()> {
    let mut claims = BTreeSet::new();
    let mut operations = BTreeSet::new();
    let mut attempts = BTreeSet::new();
    let mut samples = Vec::new();
    for trial in trials {
        require(
            trial.operation_ids.iter().all(|id| operations.insert(id))
                && trial.attempts.iter().all(|id| attempts.insert(id)),
            "duplicate_mixed_operation_across_trials",
        )?;
        samples.extend(trial.samples.iter().copied());
    }
    let observed: BTreeMap<_, _> = samples
        .iter()
        .map(|sample| ((sample.population, sample.subject), sample))
        .collect();
    for sample in claimed {
        require(
            claims.insert((sample.population, sample.subject)),
            "duplicate_projected_mixed_sla",
        )?;
        let actual = present(
            observed.get(&(sample.population, sample.subject)),
            "mixed_sla_without_measured_attempt",
        )?;
        require(
            *actual == sample,
            "projected_mixed_sla_disagrees_with_attempt",
        )?;
    }
    mixed_populations(&samples)
}
