use std::collections::BTreeSet;

use crate::alv2::types::{Clock, OperationResult, Source, SubjectRole};

use super::super::{
    imported::elapsed_between, present, recorded as source, require, Checked, Process,
};
use super::Evidence;

const MONGO: &[Source] = &[Source::MongoMajority];
const OPERATOR: &[Source] = &[Source::Operator, Source::K8sOperator];

pub(in crate::alv2::multireplica) fn verify(
    result: &OperationResult,
    clocks: &[Clock],
    input: &Evidence<'_>,
) -> Checked<()> {
    let sample = &result.sample;
    let window = present(
        sample.measurements.get("window"),
        "workload_window_measurement",
    )?;
    for (key, claimed) in [
        ("active_resource_ids", input.active_resources),
        ("paused_resource_ids", input.paused_resources),
    ] {
        require(
            source::ids(source::fact(&sample.facts, key, MONGO)?)?
                == claimed.iter().copied().collect::<BTreeSet<_>>(),
            "idle_resource_census_disagreement",
        )?;
    }
    require(
        Some(source::count(source::fact(
            &sample.facts,
            "user_request_count",
            &[Source::Runner],
        )?)?)
            == input.user_requests
            && source::boolean(source::fact(&sample.facts, "renewal_batch_enabled", MONGO)?)?
                == input.batch_enabled
            && source::boolean(source::fact(
                &sample.facts,
                "renewal_batch_override_unset",
                OPERATOR,
            )?)? == input.renewal_override_unset
            && source::count(source::fact(&sample.facts, "full_renewal_cohort", MONGO)?)?
                == input.full_owned_cohort as u64
            && source::count(source::fact(
                &sample.facts,
                "sweep_resolution_ns",
                OPERATOR,
            )?)? == input.sweep_resolution_ns,
        "idle_census_or_renewal_settings_disagreement",
    )?;
    require(
        source::ids(source::fact(&sample.facts, "ready_process_ids", OPERATOR)?)?
            == input
                .ready
                .iter()
                .map(|process| process.incarnation)
                .collect(),
        "idle_ready_census_disagreement",
    )?;
    for replica in input.replicas {
        let process = replica.cpu_time.process;
        let subject = present(
            sample.subjects.iter().find(|subject| {
                subject.role == SubjectRole::Control
                    && subject.resource_ref.as_str() == process.incarnation
            }),
            "idle_replica_subject",
        )?;
        let observed = source::observation(sample, subject)?;
        let sweeps = source::numbers(source::fact(
            &observed.facts,
            "reconciliation_sweeps_ns",
            MONGO,
        )?)?;
        require(
            source::id(source::fact(&observed.facts, "replica_id", OPERATOR)?)? == process.replica
                && sweeps == replica.reconciliation_sweeps_ns,
            "idle_replica_or_sweep_disagreement",
        )?;
    }
    let mut scans = Vec::new();
    let mut renewals = Vec::new();
    for observed in &sample.subject_observations {
        for (event_name, records) in [
            ("inventory_scan", &mut scans),
            ("renewal_tick", &mut renewals),
        ] {
            if observed.events.contains_key(event_name) {
                let event = source::event(&observed.events, event_name, MONGO)?;
                elapsed_between(&window.start.at, &event.at, clocks)?;
                elapsed_between(&event.at, &window.end.at, clocks)?;
                records.push(observed);
            }
        }
    }
    require(
        scans.len() == input.scans.len() && renewals.len() == input.renewal_ticks.len(),
        "idle_query_census_disagreement",
    )?;
    fn process(observed: &crate::alv2::types::SubjectObservation) -> Checked<Process<'_>> {
        Ok(Process {
            replica: source::id(source::fact(&observed.facts, "replica_id", MONGO)?)?,
            incarnation: source::id(source::fact(&observed.facts, "process_id", MONGO)?)?,
        })
    }
    for (observed, claim) in scans.into_iter().zip(input.scans) {
        require(
            process(observed)? == claim.process
                && source::count(source::fact(&observed.facts, "member_rank", MONGO)?)?
                    == u64::from(claim.rank)
                && source::boolean(source::fact(&observed.facts, "inventory_global", MONGO)?)?
                    == claim.inventory_global
                && source::boolean(source::fact(
                    &observed.facts,
                    "shard_predicate_verified",
                    MONGO,
                )?)? == claim.shard_predicate_verified,
            "idle_scan_scope_disagreement",
        )?;
    }
    for (observed, claim) in renewals.into_iter().zip(input.renewal_ticks) {
        require(
            process(observed)? == claim.process,
            "idle_renewal_process_disagreement",
        )?;
        for (key, actual) in [
            ("owned_agent_count", claim.owned_agents as u64),
            (
                "owner_update_many_count",
                u64::from(claim.owner_update_many),
            ),
            (
                "other_owner_command_count",
                u64::from(claim.other_owner_commands),
            ),
            (
                "lifecycle_command_count",
                u64::from(claim.lifecycle_commands),
            ),
            (
                "heartbeat_command_count",
                u64::from(claim.heartbeat_commands),
            ),
        ] {
            require(
                source::count(source::fact(&observed.facts, key, MONGO)?)? == actual,
                "idle_renewal_command_disagreement",
            )?;
        }
    }
    Ok(())
}
