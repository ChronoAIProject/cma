use std::path::Path;

use serde::Deserialize;

use super::{
    idle,
    metrics::{HttpAttempt, HttpOutcome, Series, Window},
    present, readiness, require, takeover, CheckError, Checked, Observations, Process, Workload,
};
use crate::alv2::{
    evidence::{artifact_path, decode, digest, source::ObservationScope},
    types::{Artifact, Manifest, Sample},
};

const LOCATOR: &str = "table_82_projection";
const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Projection {
    scope: ObservationScope,
    observations: Payload,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "observations")]
enum Payload {
    Readiness(Readiness),
    Idle(Idle),
    Takeover(Takeover),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    replica: String,
    incarnation: String,
}

impl Identity {
    fn as_process(&self) -> Process<'_> {
        Process {
            replica: &self.replica,
            incarnation: &self.incarnation,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Readiness {
    seeded_historical: u64,
    seeded_active: u64,
    candidate_am_image: String,
    started: Vec<Identity>,
    ready: Vec<ProcessReadiness>,
    retained_ready_path_exists: bool,
    required_indexes_verified: bool,
    migration_verified: bool,
    replaced: Vec<Identity>,
    handoffs: Vec<Handoff>,
    public_attempts: Vec<HttpOutcome>,
    public_attempt_window_covered: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProcessReadiness {
    process: Identity,
    image_digest: String,
    first_readyz_200: Option<Window>,
    local_prerequisites_verified: bool,
    catchup_pending_at_readiness: bool,
    retained_ready_agrees: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Handoff {
    from: Identity,
    to: Identity,
    subject: String,
    agent: String,
    turn: String,
    before_cursor: u64,
    after_cursor: u64,
    first_sequence: u64,
    last_sequence: u64,
    received_sequences: Vec<u64>,
    content_digest_agrees: bool,
    graceful_drain_confirmed: bool,
    unexplained_stream_termination: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Takeover {
    before: Vec<Identity>,
    survivors: Vec<Identity>,
    dead: Option<Identity>,
    abrupt_loss_verified: bool,
    worst_renewal_horizon_verified: bool,
    operations: Vec<Operation>,
    shard_recoveries: Vec<Shard>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Operation {
    subject: String,
    kind: takeover::OperationKind,
    original_operation_id: String,
    final_operation_id: String,
    original_deadline_utc_ns: String,
    final_deadline_utc_ns: String,
    shard: u16,
    initial_owner: Identity,
    final_state: Option<takeover::FinalState>,
    five_authorities_reconciled: bool,
    duplicate_effects: u64,
    residual_effects: u64,
    stale_publications: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shard {
    shard: u16,
    confirmed_owner: Identity,
    epoch_before: u64,
    confirmed_epoch: u64,
    death_to_shard_confirmation: Option<Window>,
    receiver_required: bool,
    receiver: Option<Receiver>,
    overlapping_authority_observed: bool,
    stale_authority_refused: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receiver {
    confirmed_owner: Identity,
    confirmed_epoch: u64,
    death_to_confirmation: Window,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Idle {
    window: Window,
    metric_duration_ns: u64,
    max_gap_ns: u64,
    ready: Vec<Identity>,
    active_resources: Vec<String>,
    paused_resources: Vec<String>,
    user_requests: Option<u64>,
    cpu_basis_approved: bool,
    memory_policy: Option<idle::MemoryPolicy>,
    replicas: Vec<IdleReplica>,
    sweep_resolution_ns: u64,
    scans: Vec<Scan>,
    batch_enabled: bool,
    renewal_override_unset: bool,
    full_owned_cohort: usize,
    renewal_ticks: Vec<RenewalTick>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdleReplica {
    process: Identity,
    approved_cpu_millicores: u32,
    reconciliation_sweeps_ns: Vec<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scan {
    process: Identity,
    rank: u32,
    inventory_global: bool,
    shard_predicate_verified: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RenewalTick {
    process: Identity,
    owned_agents: usize,
    owner_update_many: u32,
    other_owner_commands: u32,
    lifecycle_commands: u32,
    heartbeat_commands: u32,
}

pub(super) fn read(
    directory: &Path,
    manifest: &Manifest,
    sample: &Sample,
    workload: Workload,
) -> Checked<Projection> {
    let mut matches = sample.raw_refs.iter().filter(|artifact| {
        artifact
            .locator
            .as_ref()
            .is_some_and(|locator| locator.as_str() == LOCATOR)
    });
    let artifact = present(matches.next(), "independent_workload_observations")?;
    require(matches.next().is_none(), "duplicate_workload_projection")?;
    let projection: Projection = decode(&bytes(directory, artifact)?)
        .map_err(|_| CheckError::Failed("invalid_workload_projection"))?;
    require(
        projection.scope == ObservationScope::for_sample(manifest, sample, sample.subjects.clone())
            && matches!(
                (&projection.observations, workload),
                (
                    Payload::Readiness(_),
                    Workload::Roll5k | Workload::Startup50k
                ) | (Payload::Idle(_), Workload::Idle100)
                    | (Payload::Takeover(_), Workload::Takeover20)
            ),
        "multi_replica_projection_scope_or_workload",
    )?;
    Ok(projection)
}

fn bytes(directory: &Path, artifact: &Artifact) -> Checked<Vec<u8>> {
    let path = artifact_path(directory, artifact).map_err(|error| match error {
        crate::alv2::evidence::Error::Io(std::io::ErrorKind::NotFound) => {
            CheckError::Blocked("missing_workload_projection_file")
        }
        _ => CheckError::Failed("invalid_workload_projection_path"),
    })?;
    let bytes = crate::config::bounded_read(&path, MAX_BYTES)
        .map_err(|_| CheckError::Failed("invalid_workload_projection_file"))?;
    require(
        digest(&bytes) == artifact.sha256,
        "workload_projection_digest",
    )?;
    Ok(bytes)
}

impl Projection {
    pub(super) fn with(&self, verify: impl FnOnce(Observations<'_>) -> Checked<()>) -> Checked<()> {
        match &self.observations {
            Payload::Readiness(input) => input.verify(verify),
            Payload::Idle(input) => input.verify(verify),
            Payload::Takeover(input) => input.verify(verify),
        }
    }
}

impl Readiness {
    fn verify(&self, verify: impl FnOnce(Observations<'_>) -> Checked<()>) -> Checked<()> {
        let started: Vec<_> = self.started.iter().map(Identity::as_process).collect();
        let replaced: Vec<_> = self.replaced.iter().map(Identity::as_process).collect();
        let ready: Vec<_> = self
            .ready
            .iter()
            .map(|item| readiness::ProcessReadiness {
                process: item.process.as_process(),
                image_digest: &item.image_digest,
                first_readyz_200: item.first_readyz_200,
                local_prerequisites_verified: item.local_prerequisites_verified,
                catchup_pending_at_readiness: item.catchup_pending_at_readiness,
                retained_ready_agrees: item.retained_ready_agrees,
            })
            .collect();
        let handoffs: Vec<_> = self
            .handoffs
            .iter()
            .map(|item| readiness::Handoff {
                from: item.from.as_process(),
                to: item.to.as_process(),
                subject: &item.subject,
                agent: &item.agent,
                turn: &item.turn,
                before_cursor: item.before_cursor,
                after_cursor: item.after_cursor,
                first_sequence: item.first_sequence,
                last_sequence: item.last_sequence,
                received_sequences: &item.received_sequences,
                content_digest_agrees: item.content_digest_agrees,
                graceful_drain_confirmed: item.graceful_drain_confirmed,
                unexplained_stream_termination: item.unexplained_stream_termination,
            })
            .collect();
        let attempts: Vec<_> = self
            .public_attempts
            .iter()
            .map(|&outcome| HttpAttempt { outcome })
            .collect();
        verify(Observations::Readiness(readiness::Evidence {
            seeded_historical: self.seeded_historical,
            seeded_active: self.seeded_active,
            candidate_am_image: &self.candidate_am_image,
            started: &started,
            ready: &ready,
            retained_ready_path_exists: self.retained_ready_path_exists,
            required_indexes_verified: self.required_indexes_verified,
            migration_verified: self.migration_verified,
            replaced: &replaced,
            handoffs: &handoffs,
            public_attempts: &attempts,
            public_attempt_window_covered: self.public_attempt_window_covered,
        }))
    }
}

impl Takeover {
    fn verify(&self, verify: impl FnOnce(Observations<'_>) -> Checked<()>) -> Checked<()> {
        let before: Vec<_> = self.before.iter().map(Identity::as_process).collect();
        let survivors: Vec<_> = self.survivors.iter().map(Identity::as_process).collect();
        let operations = self
            .operations
            .iter()
            .map(|item| {
                let deadline = |value: &str| {
                    value
                        .parse::<i128>()
                        .map_err(|_| CheckError::Failed("invalid_takeover_deadline"))
                };
                Ok(takeover::Operation {
                    subject: &item.subject,
                    kind: item.kind,
                    original_operation_id: &item.original_operation_id,
                    final_operation_id: &item.final_operation_id,
                    original_deadline_utc_ns: deadline(&item.original_deadline_utc_ns)?,
                    final_deadline_utc_ns: deadline(&item.final_deadline_utc_ns)?,
                    shard: item.shard,
                    initial_owner: item.initial_owner.as_process(),
                    final_state: item.final_state,
                    five_authorities_reconciled: item.five_authorities_reconciled,
                    duplicate_effects: item.duplicate_effects,
                    residual_effects: item.residual_effects,
                    stale_publications: item.stale_publications,
                })
            })
            .collect::<Checked<Vec<_>>>()?;
        let shards: Vec<_> = self
            .shard_recoveries
            .iter()
            .map(|item| takeover::ShardRecovery {
                shard: item.shard,
                confirmed_owner: item.confirmed_owner.as_process(),
                epoch_before: item.epoch_before,
                confirmed_epoch: item.confirmed_epoch,
                death_to_shard_confirmation: item.death_to_shard_confirmation,
                receiver_required: item.receiver_required,
                receiver: item.receiver.as_ref().map(|receiver| takeover::Receiver {
                    confirmed_owner: receiver.confirmed_owner.as_process(),
                    confirmed_epoch: receiver.confirmed_epoch,
                    death_to_confirmation: receiver.death_to_confirmation,
                }),
                overlapping_authority_observed: item.overlapping_authority_observed,
                stale_authority_refused: item.stale_authority_refused,
            })
            .collect();
        verify(Observations::Takeover(takeover::Evidence {
            before: &before,
            survivors: &survivors,
            dead: self.dead.as_ref().map(Identity::as_process),
            abrupt_loss_verified: self.abrupt_loss_verified,
            worst_renewal_horizon_verified: self.worst_renewal_horizon_verified,
            operations: &operations,
            shard_recoveries: &shards,
        }))
    }
}

impl Idle {
    fn verify(&self, verify: impl FnOnce(Observations<'_>) -> Checked<()>) -> Checked<()> {
        let ready: Vec<_> = self.ready.iter().map(Identity::as_process).collect();
        let active: Vec<_> = self.active_resources.iter().map(String::as_str).collect();
        let paused: Vec<_> = self.paused_resources.iter().map(String::as_str).collect();
        let replicas: Vec<_> = self
            .replicas
            .iter()
            .map(|item| {
                let process = item.process.as_process();
                let metric = || Series {
                    process,
                    points: &[],
                };
                idle::Replica {
                    cpu_time: metric(),
                    rss_bytes: metric(),
                    working_set_bytes: metric(),
                    approved_cpu_millicores: item.approved_cpu_millicores,
                    reconciliation_sweeps_ns: &item.reconciliation_sweeps_ns,
                }
            })
            .collect();
        let scans: Vec<_> = self
            .scans
            .iter()
            .map(|item| idle::Scan {
                process: item.process.as_process(),
                rank: item.rank,
                inventory_global: item.inventory_global,
                shard_predicate_verified: item.shard_predicate_verified,
            })
            .collect();
        let renewals: Vec<_> = self
            .renewal_ticks
            .iter()
            .map(|item| idle::RenewalTick {
                process: item.process.as_process(),
                owned_agents: item.owned_agents,
                owner_update_many: item.owner_update_many,
                other_owner_commands: item.other_owner_commands,
                lifecycle_commands: item.lifecycle_commands,
                heartbeat_commands: item.heartbeat_commands,
            })
            .collect();
        verify(Observations::Idle(idle::Evidence {
            window: self.window,
            metric_duration_ns: self.metric_duration_ns,
            max_gap_ns: self.max_gap_ns,
            ready: &ready,
            active_resources: &active,
            paused_resources: &paused,
            user_requests: self.user_requests,
            cpu_basis_approved: self.cpu_basis_approved,
            memory_policy: self.memory_policy,
            replicas: &replicas,
            sweep_resolution_ns: self.sweep_resolution_ns,
            scans: &scans,
            batch_enabled: self.batch_enabled,
            renewal_override_unset: self.renewal_override_unset,
            full_owned_cohort: self.full_owned_cohort,
            renewal_ticks: &renewals,
        }))
    }
}
