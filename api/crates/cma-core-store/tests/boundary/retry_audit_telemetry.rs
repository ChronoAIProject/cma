//! The exported retry-verification counters keep their names, labels and values.
use cma_core_store::{
    agent_log_storage::{LogIntegrity, INTEGRITY_FIELD},
    agent_worker_transaction::retry_audit::telemetry::{
        fallback, read, record, CloseRetry, ReadDecision, Verification, WorkerStep,
    },
};
use layer2_core::sandbox::AgentLogCheckpoint;
use mongodb::bson::{doc, Document};

#[test]
fn close_retry_exports_empty_exposure_and_separate_verification_decisions() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _observation = metrics::set_default_local_recorder(&recorder);
    CloseRetry::initialize(false);
    CloseRetry::initialize(true);
    let caller = WorkerStep::Other("stop_agent");
    let off = CloseRetry::observe(false, true);
    read(caller, Some(off), ReadDecision::FlagDisabled);
    let on = CloseRetry::observe(true, true);
    read(caller, Some(on), ReadDecision::AuditDue);
    let hit = CloseRetry::observe(true, true);
    read(caller, Some(hit), ReadDecision::Proof);

    let rendered = metrics.render();
    let counter = |name: &str, mode: &str, cohort: &str, decision: Option<&str>| {
        rendered
            .lines()
            .find(|line| {
                line.starts_with(name)
                    && line.contains(&format!("mode=\"{mode}\""))
                    && line.contains(&format!("cohort=\"{cohort}\""))
                    && decision.is_none_or(|value| line.contains(&format!("decision=\"{value}\"")))
            })
            .unwrap()
            .rsplit_once(' ')
            .unwrap()
            .1
    };
    let eligible = "cma_agent_close_retry_eligible_attempts_total{";
    let verification = "cma_agent_close_retry_verification_total{";
    assert_eq!(counter(eligible, "off", "included", None), "1");
    assert_eq!(counter(eligible, "on", "included", None), "2");
    assert_eq!(counter(eligible, "on", "excluded", None), "0");
    assert_eq!(
        counter(verification, "off", "included", Some("flag_disabled")),
        "1"
    );
    assert_eq!(
        counter(verification, "on", "included", Some("audit_due")),
        "1"
    );
    assert_eq!(counter(verification, "on", "included", Some("proof")), "1");
    assert!(!rendered.contains("cma_agent_capacity_settlement_reads_total"));
}

#[test]
fn settlement_decisions_are_fixed_labels_and_exclude_other_callers() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let observation = metrics::set_default_local_recorder(&recorder);
    for (decision, label) in [
        (ReadDecision::FlagDisabled, "flag_disabled"),
        (ReadDecision::CohortExcluded, "cohort_excluded"),
        (ReadDecision::FullRequired, "full_required"),
        (ReadDecision::AuditDue, "audit_due"),
        (ReadDecision::Proof, "proof"),
        (ReadDecision::ProofFallback, "proof_fallback"),
        (ReadDecision::ProofError, "proof_error"),
        (ReadDecision::ConflictReuse, "conflict_reuse"),
        (ReadDecision::MarkerConflict, "marker_conflict"),
    ] {
        read(WorkerStep::CapacitySettlement("stop_agent"), None, decision);
        let rendered = metrics.render();
        let line = rendered
            .lines()
            .find(|line| {
                line.starts_with("cma_agent_capacity_settlement_reads_total{")
                    && line.contains(&format!("decision=\"{label}\""))
            })
            .unwrap();
        assert!(line.contains("worker_step=\"stop_agent\""), "{line}");
        assert!(line.ends_with(" 1"), "{line}");
    }
    let before = metrics.render();
    read(WorkerStep::Other("stop_agent"), None, ReadDecision::Proof);
    drop(observation);
    // Prometheus series ordering is unspecified; compare the exact series
    // and values without making their export order part of this contract.
    let after = metrics.render();
    let mut before_lines: Vec<_> = before.lines().collect();
    let mut after_lines: Vec<_> = after.lines().collect();
    before_lines.sort_unstable();
    after_lines.sort_unstable();
    assert_eq!(after_lines, before_lines);
    assert_eq!(
        before
            .lines()
            .filter(|line| line.starts_with("cma_agent_capacity_settlement_reads_total{"))
            .count(),
        9
    );
}

fn exported(count: impl FnOnce()) -> Vec<String> {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let observation = metrics::set_default_local_recorder(&recorder);
    count();
    drop(observation);
    let mut lines: Vec<_> = metrics
        .render()
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect();
    lines.sort_unstable();
    lines
}

#[test]
fn an_audit_outcome_is_counted_under_the_step_of_its_reader() {
    let lines = exported(|| {
        record(WorkerStep::Other("turn"), Verification::CompletedFull);
        record(WorkerStep::Other("turn"), Verification::CompletedFull);
        record(
            WorkerStep::CapacitySettlement("stop_agent"),
            Verification::SkippedProof,
        );
        record(
            WorkerStep::Other("not_applicable"),
            Verification::SkippedConflictReuse,
        );
    });
    assert_eq!(
        lines,
        [
            "cma_agent_retry_audits_total{worker_step=\"not_applicable\",outcome=\"skipped_conflict_reuse\"} 1",
            "cma_agent_retry_audits_total{worker_step=\"stop_agent\",outcome=\"skipped_proof\"} 1",
            "cma_agent_retry_audits_total{worker_step=\"turn\",outcome=\"completed_full\"} 2",
        ]
    );
}

#[test]
fn a_refused_proof_is_named_by_what_was_stored() {
    let agent = super::retained_decisions::agent();
    let proof = LogIntegrity {
        head_seq: agent.conversation.last_seq,
        entry_count: 0,
        encoded_bytes: 0,
        head_hash: [0; 32],
        bound_agent_revision: agent.revision,
        history_identity: [0; 32],
        semantic: AgentLogCheckpoint::empty(),
    };
    let stored = |proof: &LogIntegrity| doc! {INTEGRITY_FIELD: proof.to_document().unwrap()};
    let mut later = proof.clone();
    later.bound_agent_revision += 1;
    let mut further = proof.clone();
    further.head_seq += 1;
    let mut unknown = stored(&proof);
    unknown
        .get_document_mut(INTEGRITY_FIELD)
        .unwrap()
        .insert("format", 99_i64);
    for (row, reason) in [
        (Document::new(), "missing"),
        (unknown, "unsupported"),
        (stored(&later), "stale"),
        (stored(&further), "stale"),
        (stored(&proof), "untrusted"),
    ] {
        let lines = exported(|| fallback(WorkerStep::Other("turn"), &agent, &row).unwrap());
        assert_eq!(
            lines,
            [format!(
                "cma_agent_retry_audit_fallbacks_total{{worker_step=\"turn\",reason=\"{reason}\"}} 1"
            )]
        );
    }
    let broken = doc! {INTEGRITY_FIELD: "text"};
    let lines = exported(|| {
        assert!(fallback(WorkerStep::Other("turn"), &agent, &broken).is_err());
    });
    assert!(lines.is_empty());
}
