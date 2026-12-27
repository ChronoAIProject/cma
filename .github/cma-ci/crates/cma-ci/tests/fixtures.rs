//! Tiny path-only Cargo workspaces exercise the real locks, manifests, JSON
//! output and exit codes without a registry or a compiler invocation.
use serde_json::Value;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

const POLICY: &str = ".github/cma-ci/policy/architecture.toml";

struct Fixture(PathBuf);
impl Fixture {
    fn empty(case: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("{case}-{}", std::process::id()));
        Self(dir)
    }
    fn new(case: &str) -> Self {
        let f = Self::empty(case);
        f.write(
            "api/Cargo.toml",
            r#"[workspace]
resolver = "2"
members = ["caller","provider"]
exclude = ["hidden"]

[workspace.dependencies]
other = { package = "provider", path = "provider" }
"#,
        );
        f.package("api/provider", "provider", "");
        f.package(
            "api/caller",
            "caller",
            "[dependencies]\nother.workspace = true\n",
        );
        f.lock("provider", false);
        f.policy("core", true);
        f
    }
    fn package(&self, path: &str, name: &str, deps: &str) {
        self.write(&format!("{path}/src/lib.rs"), "");
        self.write(
            &format!("{path}/Cargo.toml"),
            &format!("[package]\nname = {name:?}\nversion = \"1.0.0\"\nedition = \"2021\"\n{deps}"),
        );
    }
    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn policy(&self, layer: &str, complete: bool) {
        let mut data = format!(
            r#"schema_version = 1
isolated_services = []
runtime_wire = []
schema_prefixes = []
[directions]
public = ["core"]
core = []
[[packages]]
id = "first"
name = "caller"
manifest = "api/caller/Cargo.toml"
service = "agent-manager"
layer = "public"
allow = []
[[packages]]
id = "second"
name = "provider"
manifest = "api/provider/Cargo.toml"
service = "agent-manager"
layer = "{layer}"
allow = []
"#
        );
        if !complete {
            data.truncate(data.rfind("[[packages]]").unwrap());
        }
        self.write(POLICY, &data);
    }
    fn lock(&self, dep: &str, reverse: bool) {
        let mut data=format!("version = 4\n\n[[package]]\nname = \"caller\"\nversion = \"1.0.0\"\ndependencies = [{dep:?}]\n\n[[package]]\nname = \"provider\"\nversion = \"1.0.0\"\n");
        if reverse {
            data.push_str("dependencies = [\"caller\"]\n");
        }
        if dep != "provider" {
            data.push_str(&format!(
                "\n[[package]]\nname = {dep:?}\nversion = \"1.0.0\"\n"
            ));
        }
        self.write("api/Cargo.lock", &data);
    }
    fn run(&self, mode: &str, expected: i32) -> Output {
        let result = Command::new(env!("CARGO_BIN_EXE_cma-ci"))
            .current_dir(&self.0)
            .args([
                "architecture",
                mode,
                "--workspace",
                "api",
                "--format",
                "json",
            ])
            .env("CARGO_NET_OFFLINE", "true")
            .output()
            .unwrap();
        assert_eq!(
            result.status.code(),
            Some(expected),
            "{} {}",
            String::from_utf8_lossy(&result.stderr),
            String::from_utf8_lossy(&result.stdout)
        );
        result
    }
    fn report(&self, check: i32) -> Value {
        let bytes = self.run("report", 0).stdout;
        assert_eq!(bytes, self.run("check", check).stdout);
        serde_json::from_slice(&bytes).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn renamed_inherited_target_optional_and_implicit_features() {
    let f = Fixture::new("features");
    let allowed = f.report(0);
    assert_eq!(allowed["edges"][0]["alias"], "other");
    assert_eq!(allowed["edges"][0]["to"], "provider");
    f.package(
        "api/caller",
        "caller",
        r#"[features]
gate = ["dep:other"]
bundle = ["gate"]
[target.'cfg(target_os="linux")'.dependencies]
"other" = { workspace = true, optional = true }
"#,
    );
    assert_eq!(f.report(0)["edges"][0]["resolved"], false);
    f.policy("public", true);
    let r = f.report(1);
    let s = &r["violations"][0]["path"][0];
    assert_eq!(s["line"], 9);
    assert_eq!(s["target"], r#"cfg(target_os = "linux")"#);
    assert_eq!(s["enabled_by"], serde_json::json!(["bundle", "gate"]));
    assert_eq!(r["edges"][0]["all_features"], true);
    f.package(
        "api/caller",
        "caller",
        r#"[dependencies.other]
package = "provider"
path = "../provider"
optional = true
"#,
    );
    let r = f.report(1);
    assert_eq!(r["edges"][0]["enabled_by"], serde_json::json!(["other"]));
    assert_eq!(r["edges"][0]["line"], 5);
}

#[test]
fn additional_dev_and_build_sites_are_distinct() {
    let f = Fixture::new("kinds");
    f.package(
        "api/caller",
        "caller",
        r#"[dependencies]
other.workspace = true
[dev-dependencies]
other.workspace = true
[build-dependencies]
other.workspace = true
"#,
    );
    assert_eq!(f.report(0)["summary"]["edges"], 3);
    f.policy("public", true);
    let r = f.report(1);
    assert_eq!(r["summary"]["new"], 3);
    assert_eq!(
        r["summary"]["declared"],
        serde_json::json!({"normal":1,"dev":1,"build":1})
    );
    let lines: Vec<_> = r["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["line"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, [6, 8, 10]);
}

#[test]
fn escape_and_excluded_paths_are_violations() {
    let f = Fixture::new("paths");
    for (dir, path, rule) in [
        ("outside", "../../outside", "path-outside-workspace"),
        ("api/hidden", "../hidden", "path-non-member"),
    ] {
        f.package(dir, "extra", "");
        f.package(
            "api/caller",
            "caller",
            &format!("[dev-dependencies]\nextra = {{ path = {path:?} }}\n"),
        );
        f.lock("extra", false);
        assert_eq!(f.report(1)["violations"][0]["rule"], rule);
    }
}

#[test]
fn both_modes_refuse_missing_coverage_or_unreadable_input() {
    let f = Fixture::new("coverage");
    f.policy("core", false);
    for mode in ["report", "check"] {
        let r: Value = serde_json::from_slice(&f.run(mode, 2).stdout).unwrap();
        assert_eq!(r["missing_policy"], serde_json::json!(["provider"]));
    }
    f.policy("core", true);
    f.write("api/Cargo.lock", "version = 4\n");
    assert!(f.run("report", 2).stdout.is_empty());
    f.write(POLICY, "schema_version = invalid");
    assert!(f.run("check", 2).stdout.is_empty());
}

#[test]
fn cargo_permitted_dev_cycle_is_visible() {
    let f = Fixture::new("cycle");
    assert!(f.report(0)["violations"].as_array().unwrap().is_empty());
    f.package(
        "api/provider",
        "provider",
        "[dev-dependencies]\ncaller = { path = \"../caller\" }\n",
    );
    f.lock("provider", true);
    let r = f.report(1);
    assert!(r["violations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["rule"] == "cycle" && v["path"].as_array().unwrap().len() == 2));
}

#[test]
fn dependency_identity_uses_package_even_with_custom_library_name() {
    let f = Fixture::new("libname");
    f.package(
        "api/provider",
        "provider",
        "[lib]\nname = \"alternate_lib\"\n",
    );
    f.package(
        "api/caller",
        "caller",
        "[dependencies]\nprovider = { path = \"../provider\" }\n",
    );
    let r = f.report(0);
    assert_eq!(r["edges"][0]["to"], "provider");
    assert_eq!(r["edges"][0]["resolved"], true);
}

#[test]
fn adjacent_composition_and_renamed_build_skip_have_distinct_verdicts() {
    let f = Fixture::empty("adjacent");
    f.write(
        "api/Cargo.toml",
        "[workspace]\nresolver = \"2\"\nmembers = [\"api1\", \"core2\", \"adapter3\"]\n",
    );
    f.package(
        "api/api1",
        "api1",
        "[dev-dependencies]\ncore2.path = \"../core2\"\n",
    );
    f.package(
        "api/core2",
        "core2",
        "[dependencies]\nadapter3.path = \"../adapter3\"\n",
    );
    f.package("api/adapter3", "adapter3", "");
    let write_lock = |deps| {
        f.write(
        "api/Cargo.lock",
        &format!(
            "version = 4\n\n[[package]]\nname = \"api1\"\nversion = \"1.0.0\"\ndependencies = {deps}\n\n\
             [[package]]\nname = \"core2\"\nversion = \"1.0.0\"\ndependencies = [\"adapter3\"]\n\n\
             [[package]]\nname = \"adapter3\"\nversion = \"1.0.0\"\n"
        ),
    )
    };
    write_lock("[\"core2\"]");
    let mut policy = String::from(
        "schema_version = 1\nisolated_services = []\nruntime_wire = []\nschema_prefixes = []\n\
         [directions]\npublic = [\"core\"]\ncore = [\"adapter\"]\nadapter = []\n",
    );
    for (name, layer) in [
        ("api1", "public"),
        ("core2", "core"),
        ("adapter3", "adapter"),
    ] {
        policy.push_str(&format!(
            "\n[[packages]]\nid = {name:?}\nname = {name:?}\nmanifest = \"api/{name}/Cargo.toml\"\n\
             service = \"agent-manager\"\nlayer = {layer:?}\nallow = []\n"
        ));
    }
    f.write(POLICY, &policy);
    let clean = f.report(0);
    assert_eq!(clean["summary"]["conforms"], true);
    assert_eq!(clean["violations"], serde_json::json!([]));

    f.package(
        "api/api1",
        "api1",
        "[dev-dependencies]\ncore2.path = \"../core2\"\n[build-dependencies]\n\
         bridge = { package = \"adapter3\", path = \"../adapter3\" }\n",
    );
    write_lock("[\"adapter3\", \"core2\"]");
    let r = f.report(1);
    let issues = r["violations"].as_array().unwrap();
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0]["rule"], "layer-direction");
    assert_eq!(issues[0]["known"], false);
    let hops = issues[0]["path"].as_array().unwrap();
    assert_eq!(hops.len(), 1);
    assert_eq!(hops[0]["from"], "api1");
    assert_eq!(hops[0]["to"], "adapter3");
    assert_eq!(hops[0]["alias"], "bridge");
    assert_eq!(hops[0]["kind"], "build");
}
