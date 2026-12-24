#![forbid(unsafe_code)]
mod cargo;

use cma_ci_logic::{evaluate, Counts, EdgeKind, Policy, Report, Site};
use std::{env, fs, path::PathBuf, process::ExitCode};

const USAGE: &str =
    "usage: cma-ci architecture report|check --workspace PATH [--policy PATH] [--format text|json]";

fn show_site(s: &Site) -> String {
    let kind = match s.kind {
        EdgeKind::Normal => "normal",
        EdgeKind::Dev => "dev",
        EdgeKind::Build => "build",
    };
    let mut fields = vec![kind.to_owned(), format!("{}:{}", s.manifest, s.line)];
    if let Some(alias) = &s.alias {
        fields.push(format!("alias={alias}"));
    }
    if let Some(target) = &s.target {
        fields.push(format!("target={target}"));
    }
    if s.optional {
        fields.push(format!("optional enabled_by={}", s.enabled_by.join(",")));
    }
    if !s.requested.is_empty() {
        fields.push(format!("features={}", s.requested.join(",")));
    }
    if s.no_default_features {
        fields.push("no-default-features".into());
    }
    format!("{} -> {} [{}]", s.from, s.to, fields.join(" "))
}

fn counts(label: &str, c: &Counts) {
    println!(
        "{label}: {} (normal {}, dev {}, build {})",
        c.normal + c.dev + c.build,
        c.normal,
        c.dev,
        c.build
    );
}

fn render(report: &Report) {
    let s = &report.summary;
    println!("Architecture report for {} packages", s.packages);
    counts("Declared local edges", &s.declared);
    counts("Resolved by default", &s.resolved);
    counts("Resolved with all features", &s.all_features);
    println!("Violations: {} known, {} new", s.known, s.new);
    println!(
        "Passes transition: {}. Conforms: {}.",
        s.passes_transition, s.conforms
    );
    for name in &report.missing_policy {
        println!("Missing policy row for {name}");
    }
    for v in &report.violations {
        let status = if v.known { "known" } else { "new" };
        println!("{status} {}: {} -> {}", v.rule, v.from, v.to);
        for site in &v.path {
            println!("  {}", show_site(site));
        }
    }
    println!("Local dependencies");
    for edge in &report.edges {
        let state = if edge.resolved {
            "default"
        } else if edge.all_features {
            "all-features only"
        } else {
            "declaration only"
        };
        println!("  {} ({state})", show_site(&edge.site));
    }
}

fn run() -> Result<ExitCode, String> {
    let mut args = env::args().skip(1);
    let check = match (args.next().as_deref(), args.next().as_deref()) {
        (Some("architecture"), Some("report")) => false,
        (Some("architecture"), Some("check")) => true,
        _ => return Err(USAGE.into()),
    };
    let (mut workspace, mut policy, mut format) = (None, None, None);
    while let Some(key) = args.next() {
        let value = args.next().filter(|v| !v.starts_with("--")).ok_or(USAGE)?;
        match key.as_str() {
            "--workspace" if workspace.is_none() => workspace = Some(PathBuf::from(value)),
            "--policy" if policy.is_none() => policy = Some(PathBuf::from(value)),
            "--format" if format.is_none() && matches!(value.as_str(), "json" | "text") => {
                format = Some(value)
            }
            _ => return Err(USAGE.into()),
        }
    }
    let root = workspace
        .ok_or(USAGE)?
        .canonicalize()
        .map_err(|e| format!("workspace: {e}"))?;
    let policy_file =
        policy.unwrap_or_else(|| root.join("../.github/cma-ci/policy/architecture.toml"));
    let input = fs::read_to_string(&policy_file)
        .map_err(|e| format!("cannot read architecture policy: {e}"))?;
    let policy: Policy =
        toml::from_str(&input).map_err(|e| format!("invalid architecture policy: {e}"))?;
    let graph = cargo::read_workspace(&root)?;
    let report = evaluate(&graph, &policy)?;
    if format.as_deref() == Some("json") {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        );
    } else {
        render(&report);
    }
    Ok(if !report.missing_policy.is_empty() {
        ExitCode::from(2)
    } else if check && report.summary.new > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn main() -> ExitCode {
    run().unwrap_or_else(|e| {
        eprintln!("cma-ci: {e}");
        ExitCode::from(2)
    })
}
