use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    process::Command,
};

fn json(cmd: &mut Command) -> Value {
    let result = cmd.output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(&result.stdout).unwrap()
}

fn name(v: &Value) -> &str {
    v.as_str().unwrap()
}

fn kind(v: &Value) -> &str {
    v.as_str().unwrap_or("normal")
}

#[test]
fn compare_report_with_independent_cargo_metadata() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .canonicalize()
        .unwrap();
    let report = json(
        Command::new(env!("CARGO_BIN_EXE_cma-ci"))
            .current_dir(&root)
            .args([
                "architecture",
                "report",
                "--workspace",
                "api",
                "--format",
                "json",
            ]),
    );
    let workflow_report = json(
        Command::new(env!("CARGO_BIN_EXE_cma-ci"))
            .current_dir(root.join(".github/cma-ci"))
            .args([
                "architecture",
                "report",
                "--workspace",
                "../../api",
                "--policy",
                "policy/architecture.toml",
                "--format",
                "json",
            ]),
    );
    assert_eq!(report, workflow_report);
    let api = root.join("api");
    let read = |extra: &[&str]| {
        json(
            Command::new("cargo")
                .current_dir(&api)
                .args(["metadata", "--locked", "--format-version", "1"])
                .args(extra),
        )
    };
    let metadata = read(&[]);
    let members: BTreeSet<_> = metadata["workspace_members"]
        .as_array()
        .unwrap()
        .iter()
        .map(name)
        .collect();
    let packages: BTreeMap<_, _> = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| members.contains(name(&p["id"])))
        .map(|p| (name(&p["id"]), p))
        .collect();
    assert_eq!(members.len(), packages.len());
    assert_eq!(
        members.len(),
        report["summary"]["packages"].as_u64().unwrap() as usize
    );

    // This reader uses dependency records and Cargo package IDs directly,
    // independently of the command's TOML adapter and resolution indexes.
    let mut declarations = BTreeSet::new();
    for p in packages.values() {
        for dep in p["dependencies"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["path"].is_string())
        {
            let alias = dep["rename"].as_str().unwrap_or_else(|| name(&dep["name"]));
            let destination = name(&dep["name"]);
            assert!(declarations.insert((
                name(&p["name"]),
                destination,
                alias,
                kind(&dep["kind"]),
                dep["target"].as_str(),
                dep["optional"].as_bool().unwrap()
            )));
        }
    }
    let edges = report["edges"].as_array().unwrap();
    assert_eq!(edges.len(), declarations.len());
    assert_eq!(edges.len() as u64, report["summary"]["edges"]);
    let observed: BTreeSet<_> = edges
        .iter()
        .map(|e| {
            let alias = e["alias"].as_str().unwrap_or_else(|| name(&e["to"]));
            (
                name(&e["from"]),
                name(&e["to"]),
                alias,
                name(&e["kind"]),
                e["target"].as_str(),
                e["optional"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(observed, declarations);

    for (key, data) in [
        ("resolved", metadata.clone()),
        ("all_features", read(&["--all-features"])),
    ] {
        let mut expected = BTreeSet::new();
        for node in data["resolve"]["nodes"].as_array().unwrap() {
            let Some(from) = packages.get(name(&node["id"])) else {
                continue;
            };
            for dep in node["deps"].as_array().unwrap() {
                let Some(to) = packages.get(name(&dep["pkg"])) else {
                    continue;
                };
                for k in dep["dep_kinds"].as_array().unwrap() {
                    expected.insert((
                        name(&from["name"]),
                        name(&to["name"]),
                        kind(&k["kind"]),
                        k["target"].as_str(),
                    ));
                }
            }
        }
        let actual: Vec<_> = edges
            .iter()
            .filter(|e| e[key] == true)
            .map(|e| {
                (
                    name(&e["from"]),
                    name(&e["to"]),
                    name(&e["kind"]),
                    e["target"].as_str(),
                )
            })
            .collect();
        assert_eq!(actual.len(), expected.len());
        assert_eq!(actual.into_iter().collect::<BTreeSet<_>>(), expected);
    }
}
