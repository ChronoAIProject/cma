use super::coverage;
use crate::alv2::types::{Artifact, Check, Manifest, Ns, Report, Verdict};
use std::fmt::Write;

pub(super) fn render(report: &Report, manifest: &Manifest) -> String {
    let mut text = String::new();
    writeln!(text, "# Qualification report\n").unwrap();
    writeln!(
        text,
        "Run `{}` in the `{}` lane has evidence verdict **{}**.\n",
        report.run_id.as_str(),
        match report.lane {
            crate::alv2::types::Lane::LocalCmaV2 => "local-cma-v2",
            crate::alv2::types::Lane::Staging => "staging",
        },
        match report.global_verdict {
            Verdict::Pass => "PASS",
            Verdict::Fail => "FAIL",
            Verdict::Blocked => "BLOCKED",
        }
    )
    .unwrap();
    for (label, value) in [
        ("Candidate commit", report.candidate_commit.as_str()),
        ("Runner commit", manifest.runner_sha.as_str()),
        ("Manifest SHA-256", report.manifest_sha256.as_str()),
        ("Validator SHA-256", report.validator_sha256.as_str()),
        ("Rules SHA-256", report.rules_sha256.as_str()),
        (
            "Review payload SHA-256",
            report.review_payload_sha256.as_str(),
        ),
    ] {
        writeln!(text, "- {label} `{value}`").unwrap();
    }
    writeln!(
        text,
        "- Runtime contract `{}`\n- Preflight `{:?}`",
        manifest.preflight.runtime_contract.get(),
        manifest.preflight.status,
    )
    .unwrap();
    write!(text, "- Cleanup").unwrap();
    match &report.cleanup_ref {
        Some(artifact) => link(&mut text, artifact),
        None => write!(text, " evidence missing").unwrap(),
    }
    text.push('\n');
    text.push_str("\n## Images\n\n");
    for image in &manifest.images {
        write!(
            text,
            "- {:?} digest `{}` from `{}`.",
            image.role,
            image.digest.as_str(),
            image.source_commit.as_str(),
        )
        .unwrap();
        link(&mut text, &image.witness);
        text.push('\n');
    }
    text.push_str("\n## Frozen inputs\n\n");
    for file in &report.input_digests {
        writeln!(
            text,
            "- SHA-256 `{}` for {} records. [{}](./{})",
            file.sha256.as_str(),
            file.records.get(),
            file.path.as_str(),
            file.path.as_str(),
        )
        .unwrap();
    }

    text.push_str(
        "\n## Rows\n\n| Row | Planned | Completed | Failed | Blocked | Realism | Verdict |\n",
    );
    text.push_str("| --- | ---: | ---: | ---: | ---: | ---: | --- |\n");
    for row in &report.rows {
        writeln!(
            text,
            "| {} | {} | {} | {} | {} | {} | {:?} |",
            coverage::requirement(row.row_id).id,
            row.planned_cases.get(),
            row.completed_cases.get(),
            row.failed_cases.get(),
            row.blocked_cases.get(),
            row.realism_pass_count.get(),
            row.verdict,
        )
        .unwrap();
    }
    for row in &report.rows {
        if row.populations.is_empty() {
            continue;
        }
        writeln!(
            text,
            "\n## {} populations\n",
            coverage::requirement(row.row_id).id
        )
        .unwrap();
        text.push_str("| Population | Metric | Measured | Failed | Missing | Warmup | P50 ns | P95 ns | Max ns |\n");
        text.push_str("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n");
        for stats in &row.populations {
            writeln!(
                text,
                "| {} | {} | {} / {} | {} | {} | {} | {} | {} | {} |",
                stats.population.as_str(),
                stats.metric.as_str(),
                stats.n.get(),
                stats.n_planned.get(),
                stats.n_failed.get(),
                stats.n_missing.get(),
                stats.n_warmup.get(),
                elapsed(stats.p50_ns),
                elapsed(stats.p95_ns),
                elapsed(stats.max_ns),
            )
            .unwrap();
        }
    }
    for (verdict, heading) in [
        (Verdict::Fail, "Failed checks"),
        (Verdict::Blocked, "Missing evidence"),
    ] {
        writeln!(text, "\n## {heading}\n").unwrap();
        let global = report.global_checks.iter().map(|check| ("Global", check));
        let rows = report.rows.iter().flat_map(|row| {
            let label = coverage::requirement(row.row_id).id;
            row.checks
                .iter()
                .chain(row.populations.iter().flat_map(|stats| &stats.checks))
                .map(move |check| (label, check))
        });
        for (scope, check) in global
            .chain(rows)
            .filter(|(_, check)| check.verdict == verdict)
        {
            finding(&mut text, scope, check);
        }
    }
    text
}

fn elapsed(value: Option<Ns>) -> String {
    value
        .map(|ns| ns.get().to_string())
        .unwrap_or_else(|| "—".into())
}

fn finding(text: &mut String, scope: &str, check: &Check) {
    write!(
        text,
        "- {scope} `{}` reports `{}`.",
        check.check_id.as_str(),
        check.reason_code.as_str(),
    )
    .unwrap();
    if let Some(observed) = &check.observed {
        let observed = serde_json::to_string(observed).expect("validated evidence value");
        write!(text, " Observed `{observed}`.").unwrap();
    }
    if !check.sample_ids.is_empty() {
        let samples = check
            .sample_ids
            .iter()
            .map(|id| id.as_str())
            .collect::<Vec<_>>();
        write!(text, " Samples `{}`.", samples.join("`, `")).unwrap();
    }
    for artifact in &check.evidence_refs {
        link(text, artifact);
    }
    text.push('\n');
}

fn link(text: &mut String, artifact: &Artifact) {
    write!(text, " [{}](./{})", artifact.path, artifact.path).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alv2::{
        evidence::tests as fixture,
        gate::{report, validator_fixtures},
        types::Purpose,
    };

    #[test]
    fn human_report_keeps_failure_and_missing_evidence_with_artifact_links() {
        let root = tempfile::tempdir().unwrap();
        let bundle = validator_fixtures::empty_bundle(Purpose::RowDiagnostic);
        let mut report = report::compute(root.path(), &bundle).unwrap();
        let mut failure = report::missing("exact_maximum");
        failure.verdict = Verdict::Fail;
        failure.sample_ids.push(fixture::id("case-sample"));
        failure.evidence_refs.push(fixture::artifact("observed"));
        report.global_checks.push(failure);
        report.global_verdict = Verdict::Fail;
        let summary = render(&report, &bundle.manifest);
        assert!(summary.contains("in the `local-cma-v2` lane has evidence verdict **FAIL**."));
        assert!(summary.contains("## Failed checks\n\n- Global `exact_maximum`"));
        assert!(summary.contains(
            "Samples `case-sample`. [artifacts/observed.json](./artifacts/observed.json)"
        ));
        assert!(summary.contains("## Missing evidence\n\n"));
        assert!(summary.contains("- Global `cleanup_witness`"));
    }
}
