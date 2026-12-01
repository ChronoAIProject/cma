use super::{
    require, validate_recorded, Case, Evaluation, Finding, Home, Observation, Operation, Pause,
    SandboxState, TimeWindow,
};
use crate::alv2::{
    evidence::{sample_latency, verify_artifact, Error},
    reconcile,
    types::{
        Coverage, Domain, Event, Fact, FactItem, FactValue, Id, Int, Manifest, OperationResult,
        Reconcile, ReconcileStatus, Source, Stage, Subject, SubjectRole, Verdict,
    },
};
use std::{collections::BTreeSet, io::ErrorKind, path::Path, time::Duration};

/// Reconstruct Pause from source-scoped reconciliation, verified artifacts and event stamps.
pub fn validate_imported_pause(
    case: &Case,
    manifest: &Manifest,
    result: &OperationResult,
    bundle_root: &Path,
) -> Vec<Finding> {
    if !matches!(
        case.operation,
        Operation::ManualPause | Operation::IdlePause
    ) {
        return vec![Finding::Failed("pause_case_identity")];
    }
    let observation = match project(case, manifest, result, bundle_root) {
        Ok(observation) => observation,
        Err(finding) => return vec![finding],
    };
    let mut findings = validate_recorded(case, result, Observation::Pause(&observation), false);
    if let Err(finding) = compare_summary(result, &observation) {
        findings.push(finding);
    }
    findings
}

fn compare_summary(result: &OperationResult, pause: &Pause<'_>) -> Evaluation {
    let count = |value: u64| {
        i64::try_from(value)
            .ok()
            .and_then(|value| Int::new(value).ok())
            .map(FactValue::Int)
            .ok_or(Finding::Failed("pause_summary_count"))
    };
    let identity = |value: &str| {
        Id::new(value)
            .map(FactValue::Id)
            .map_err(|_| Finding::Failed("pause_summary_identity"))
    };
    for (key, expected) in [
        (
            "eligible_child_count",
            count(pause.eligible_children.len() as u64)?,
        ),
        (
            "paused_child_count",
            count(pause.paused_children.len() as u64)?,
        ),
        (
            "live_pod_count",
            count(pause.settled_owned_compute.len() as u64)?,
        ),
        ("pvc_bound", FactValue::Bool(pause.settled_home.bound)),
        (
            "pvc_capacity_bytes",
            count(pause.settled_home.capacity_bytes)?,
        ),
        ("pvc_access_mode", identity(pause.settled_home.access_mode)?),
        ("original_pvc_ref", identity(pause.original_pvc)?),
        ("final_pvc_ref", identity(pause.settled_home.pvc)?),
        (
            "idle_eligibility_observed",
            FactValue::Bool(pause.idle_eligible.is_some()),
        ),
        ("sandbox_state_after", identity("paused")?),
    ] {
        let claimed = result.sample.facts.get(key).ok_or(Finding::Blocked(key))?;
        require(claimed.value == expected, key)?;
    }
    Ok(())
}

fn project<'a>(
    case: &Case,
    manifest: &Manifest,
    result: &'a OperationResult,
    root: &Path,
) -> Result<Pause<'a>, Finding> {
    let sample = &result.sample;
    let mut primary = sample
        .subjects
        .iter()
        .filter(|subject| subject.role == SubjectRole::Primary);
    let sandbox = primary
        .next()
        .ok_or(Finding::Blocked("pause_sandbox_subject"))?;
    require(primary.next().is_none(), "pause_sandbox_subject")?;

    let records = Records { root, result };
    let original = records.get(sandbox, Domain::K, Stage::Before)?;
    let terminal = records.get(sandbox, Domain::K, Stage::Terminal)?;
    let settled = records.get(sandbox, Domain::K, Stage::Settled)?;
    let original_compute = records.ids(original, "pod_ids")?;
    let warm_spares = records.ids(original, "warm_spare_ids")?;
    require(
        original_compute.is_disjoint(&warm_spares)
            && warm_spares.iter().all(|spare| {
                original
                    .excluded_refs
                    .iter()
                    .any(|reference| reference.as_str() == *spare)
            }),
        "pause_warm_spare_scope",
    )?;
    require(
        records.ids(terminal, "pod_ids")?.is_empty()
            && records.count(terminal, "live_compute_count")? == 0
            && records.count(settled, "live_compute_count")? == 0,
        "pause_original_compute_absent",
    )?;
    let settled_owned_compute = records.ids(settled, "pod_ids")?;
    let original_pvc = records.id(original, "pvc_ref")?;
    let pvc = records.id(settled, "pvc_ref")?;
    let settled_home = Home {
        pvc,
        bound: records.ids(settled, "bound_pvc_ids")?.contains(pvc),
        capacity_bytes: records.count(settled, "pvc_capacity_bytes")?,
        access_mode: records.id(settled, "pvc_access_mode")?,
    };
    require(
        records.id(terminal, "pvc_ref")? == original_pvc
            && records
                .ids(terminal, "bound_pvc_ids")?
                .contains(original_pvc),
        "pause_terminal_home_retained",
    )?;

    let parent_before = records.get(sandbox, Domain::M, Stage::Before)?;
    let parent_terminal = records.get(sandbox, Domain::M, Stage::Terminal)?;
    let parent_settled = records.get(sandbox, Domain::M, Stage::Settled)?;
    require(
        records.id(parent_before, "sandbox_state")? == "active"
            && records.id(parent_terminal, "sandbox_state")? == "paused"
            && records.id(parent_settled, "sandbox_state")? == "paused",
        "pause_sandbox_transition",
    )?;
    let original_agents = records.ids(parent_before, "agent_ids")?;
    let settled_agents = records.ids(parent_settled, "agent_ids")?;
    require(
        original_agents == settled_agents,
        "pause_agent_roster_retained",
    )?;

    let mut eligible_children = BTreeSet::new();
    let mut paused_children = BTreeSet::new();
    for child in sample
        .subjects
        .iter()
        .filter(|subject| subject.role == SubjectRole::Child)
    {
        let child_id = child.resource_ref.as_str();
        require(
            child.owner_ref == sandbox.owner_ref
                && original_agents.contains(child_id)
                && eligible_children.insert(child_id),
            "pause_child_identity",
        )?;
        let before = records.get(child, Domain::M, Stage::Before)?;
        require(
            matches!(
                records.id(before, "agent_state")?,
                "ready" | "working" | "waiting_approval"
            ),
            "pause_child_eligibility",
        )?;
        let terminal = records.get(child, Domain::M, Stage::Terminal)?;
        let settled = records.get(child, Domain::M, Stage::Settled)?;
        if records.id(terminal, "agent_state")? == "paused"
            && records.id(settled, "agent_state")? == "paused"
        {
            paused_children.insert(child_id);
        }
    }

    records.unchanged(
        sandbox,
        Domain::N,
        &["active_key_ids", "issuance_ids", "reservation_ids"],
    )?;
    records.unchanged(
        sandbox,
        Domain::G,
        &[
            "channel_ids",
            "connection_ids",
            "consumer_ids",
            "active_binding_ids",
        ],
    )?;

    let clocks: Vec<_> = manifest
        .clocks
        .iter()
        .chain(&sample.observed_clocks)
        .cloned()
        .collect();
    let event = |key, sources: &[Source]| -> Result<&Event, Finding> {
        let event = sample.events.get(key).ok_or(Finding::Blocked(key))?;
        records.witness(&event.witness.artifact)?;
        require(sources.contains(&event.witness.source), key)?;
        Ok(event)
    };
    let paused = event("sandbox_paused", &[Source::MongoMajority])?;
    let pod_absent = event("pod_absence_confirmed", &[Source::K8sOperator])?;
    let (start, idle_eligible, admitted_at) = if case.operation == Operation::IdlePause {
        let eligible = event(
            "idle_eligible",
            &[Source::MongoMajority, Source::ServiceMetrics],
        )?;
        let admitted = event("durable_admitted", &[Source::MongoMajority])?;
        let elapsed = sample_latency(&eligible.at, &admitted.at, &clocks)
            .map_err(|_| Finding::Failed("idle_eligibility_clock"))?;
        let admitted_at = TimeWindow::new(elapsed.lower_ns, elapsed.upper_ns)
            .ok_or(Finding::Failed("idle_eligibility_clock"))?;
        (eligible, TimeWindow::new(0, 0), admitted_at)
    } else {
        let dispatch = event("dispatch", &[Source::Runner])?;
        let admitted = event("durable_admitted", &[Source::MongoMajority])?;
        let elapsed = sample_latency(&dispatch.at, &admitted.at, &clocks)
            .map_err(|_| Finding::Failed("pause_admission_clock"))?;
        let admitted_at = TimeWindow::new(elapsed.lower_ns, elapsed.upper_ns)
            .ok_or(Finding::Failed("pause_admission_clock"))?;
        (dispatch, None, admitted_at)
    };
    let measure = sample
        .measurements
        .get("e2e")
        .ok_or(Finding::Blocked("pause_e2e"))?;
    records.witness(&measure.witness.artifact)?;
    require(&measure.start == start, "pause_e2e_start")?;
    let elapsed = |end: &Event| -> Result<Duration, Finding> {
        let elapsed = sample_latency(&start.at, &end.at, &clocks)
            .map_err(|_| Finding::Failed("pause_e2e_clock"))?;
        if elapsed.lower_ns < 0 {
            return Err(Finding::Blocked("pause_e2e_clock"));
        }
        let nanos =
            u64::try_from(elapsed.upper_ns).map_err(|_| Finding::Failed("pause_e2e_clock"))?;
        Ok(Duration::from_nanos(nanos))
    };
    let e2e = elapsed(paused)?.max(elapsed(pod_absent)?);
    let recorded_bounds = sample_latency(&measure.start.at, &measure.end.at, &clocks)
        .map_err(|_| Finding::Failed("pause_e2e_clock"))?;
    let recorded =
        i128::try_from(measure.value.get()).map_err(|_| Finding::Failed("pause_e2e_clock"))?;
    require(
        (&measure.end == paused || &measure.end == pod_absent)
            && elapsed(&measure.end)? == e2e
            && (recorded_bounds.lower_ns..=recorded_bounds.upper_ns).contains(&recorded),
        "pause_e2e_terminal_proof",
    )?;
    Ok(Pause {
        eligible_children,
        paused_children,
        original_compute,
        settled_owned_compute,
        original_pvc,
        settled_home,
        state: SandboxState::Paused,
        idle_eligible,
        admitted_at,
        e2e,
    })
}

struct Records<'a> {
    root: &'a Path,
    result: &'a OperationResult,
}

impl<'a> Records<'a> {
    fn witness(&self, artifact: &crate::alv2::types::Artifact) -> Evaluation {
        verify_artifact(self.root, artifact).map_err(|error| match error {
            Error::Io(ErrorKind::NotFound) => Finding::Blocked("pause_source_artifact"),
            _ => Finding::Failed("pause_source_artifact"),
        })
    }

    fn get(
        &self,
        subject: &Subject,
        domain: Domain,
        stage: Stage,
    ) -> Result<&'a Reconcile, Finding> {
        let mut matching = self.result.reconciliation.iter().filter(|record| {
            record.subject_ref == subject.subject_ref
                && record.authority == domain
                && record.stage == stage
        });
        let record = matching
            .next()
            .ok_or(Finding::Blocked("pause_source_record"))?;
        require(matching.next().is_none(), "pause_duplicate_source_record")?;
        if record.coverage != Coverage::Complete || record.status != ReconcileStatus::Observed {
            return Err(Finding::Blocked("pause_source_record"));
        }
        self.witness(&record.witness.artifact)?;
        Ok(record)
    }

    fn fact(&self, record: &'a Reconcile, key: &'static str) -> Result<&'a Fact, Finding> {
        let fact = record.facts.get(key).ok_or(Finding::Blocked(key))?;
        self.witness(&fact.witness.artifact)?;
        Ok(fact)
    }

    fn id(&self, record: &'a Reconcile, key: &'static str) -> Result<&'a str, Finding> {
        match &self.fact(record, key)?.value {
            FactValue::Id(id) => Ok(id.as_str()),
            _ => Err(Finding::Failed(key)),
        }
    }

    fn ids(&self, record: &'a Reconcile, key: &'static str) -> Result<BTreeSet<&'a str>, Finding> {
        let FactValue::Array(items) = &self.fact(record, key)?.value else {
            return Err(Finding::Failed(key));
        };
        let mut ids = BTreeSet::new();
        for item in items {
            match item {
                FactItem::Id(id) if ids.insert(Id::as_str(id)) => {}
                _ => return Err(Finding::Failed(key)),
            }
        }
        Ok(ids)
    }

    fn count(&self, record: &'a Reconcile, key: &'static str) -> Result<u64, Finding> {
        match self.fact(record, key)?.value {
            FactValue::Int(value) => u64::try_from(value.get()).map_err(|_| Finding::Failed(key)),
            _ => Err(Finding::Failed(key)),
        }
    }

    fn unchanged(&self, subject: &Subject, domain: Domain, keys: &[&'static str]) -> Evaluation {
        let before = self.get(subject, domain, Stage::Before)?;
        let settled = self.get(subject, domain, Stage::Settled)?;
        for key in keys {
            self.fact(before, key)?;
            self.fact(settled, key)?;
        }
        match reconcile::retained(before, settled, keys) {
            Verdict::Pass => Ok(()),
            Verdict::Blocked => Err(Finding::Blocked("pause_external_inventory")),
            Verdict::Fail => Err(Finding::Failed("pause_external_inventory")),
        }
    }
}

#[cfg(test)]
mod tests;
