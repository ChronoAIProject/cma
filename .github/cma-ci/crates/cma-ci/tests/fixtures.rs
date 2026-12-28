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
[services]
orchard = {{ direct_edge_rule = "helper-edge" }}
[directions]
public = ["core"]
core = []
[[packages]]
id = "first"
name = "caller"
manifest = "api/caller/Cargo.toml"
service = "orchard"
layer = "public"
allow = []
[[packages]]
id = "second"
name = "provider"
manifest = "api/provider/Cargo.toml"
service = "orchard"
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
fn renamed_services_use_declared_rules_and_isolation() {
    for (first, second, direct_rule, other_rule) in [
        ("florist", "nursery", "helper-edge", "gateway-tier"),
        ("glacier", "summit", "gateway-tier", "helper-edge"),
    ] {
        let f = Fixture::new(first);
        let policy = |allow: &str, isolated: &str| {
            format!(
                r#"schema_version = 1
isolated_services = [{isolated}]
runtime_wire = []
schema_prefixes = []
directions = {{}}
[services]
{first} = {{ direct_edge_rule = {direct_rule:?} }}
{second} = {{ direct_edge_rule = {other_rule:?} }}
[[packages]]
id = "caller"
name = "caller"
manifest = "api/caller/Cargo.toml"
service = {first:?}
layer = "helper"
allow = [{allow}]
[[packages]]
id = "provider"
name = "provider"
manifest = "api/provider/Cargo.toml"
service = {second:?}
layer = "helper"
allow = []
"#,
            )
        };
        f.write(POLICY, &policy(r#""provider""#, ""));
        assert_eq!(f.report(0)["summary"]["conforms"], true);

        f.write(POLICY, &policy("", ""));
        let unlisted = f.report(1);
        assert_eq!(unlisted["summary"]["new"], 1);
        assert_eq!(unlisted["violations"][0]["rule"], direct_rule);
        assert_eq!(unlisted["violations"][0]["from"], "caller");
        assert_eq!(unlisted["violations"][0]["to"], "provider");

        f.write(
            POLICY,
            &policy(r#""provider""#, &format!("[{second:?}, {first:?}]")),
        );
        let isolated = f.report(1);
        assert_eq!(isolated["summary"]["new"], 1);
        assert_eq!(isolated["violations"][0]["rule"], "service-isolation");
    }
}

#[test]
fn policy_refuses_unknown_services_and_invalid_service_schema() {
    let f = Fixture::new("service-schema");
    let valid = fs::read_to_string(f.0.join(POLICY)).unwrap();
    let declaration = r#"orchard = { direct_edge_rule = "helper-edge" }"#;
    assert_eq!(f.report(0)["summary"]["conforms"], true);
    for (policy, expected) in [
        (
            valid.replace(declaration, ""),
            "unknown service \"orchard\"",
        ),
        (
            valid.replace("service = \"orchard\"\n", ""),
            "missing field `service`",
        ),
        (
            valid.replace("service = \"orchard\"", "service = \"orchrd\""),
            "unknown service \"orchrd\"",
        ),
        (
            valid.replace(
                "isolated_services = []",
                "isolated_services = [[\"orchard\", \"unknown\"]]",
            ),
            "unknown service \"unknown\" in isolated_services",
        ),
        (
            valid.replace(
                declaration,
                &format!("{declaration}\nruntime = {{ direct_edge_rule = \"helper-edge\" }}"),
            ),
            "invalid policy service name \"runtime\"",
        ),
        (
            valid.replace(
                declaration,
                &format!("{declaration}\n\"Bad Name\" = {{ direct_edge_rule = \"helper-edge\" }}"),
            ),
            "invalid policy service name \"Bad Name\"",
        ),
        (
            valid.replace("helper-edge", "helper-edg"),
            "unknown variant `helper-edg`",
        ),
        (
            valid.replace(declaration, "orchard = {}"),
            "missing field `direct_edge_rule`",
        ),
        (
            valid.replace(
                declaration,
                r#"orchard = { direct_edge_rule = "helper-edge", allow_all = true }"#,
            ),
            "unknown field `allow_all`",
        ),
    ] {
        f.write(POLICY, &policy);
        let refused = f.run("check", 2);
        assert!(refused.stdout.is_empty());
        let detail = String::from_utf8_lossy(&refused.stderr);
        assert!(detail.contains(expected), "{detail}");
    }
}

#[test]
fn literal_self_dev_approval_matches_the_manifest_alias() {
    let f = Fixture::empty("self-dev");
    f.write(
        "api/Cargo.toml",
        "[workspace]\nresolver = \"2\"\nmembers = [\"panel\"]\n",
    );
    f.write(
        "api/Cargo.lock",
        "version = 4\n\n[[package]]\nname = \"panel\"\nversion = \"1.0.0\"\ndependencies = [\"panel\"]\n",
    );
    let policy = |exemption: &str| {
        format!(
            r#"schema_version = 1
isolated_services = []
runtime_wire = []
schema_prefixes = []
directions = {{}}
[services]
observatory = {{ direct_edge_rule = "helper-edge", allowed_self_dev = [{exemption}] }}
[[packages]]
id = "panel"
name = "panel"
manifest = "api/panel/Cargo.toml"
service = "observatory"
layer = "helper"
allow = []
"#,
        )
    };
    f.package(
        "api/panel",
        "panel",
        "[dev-dependencies]\npanel = { path = \".\" }\n",
    );
    f.write(POLICY, &policy(""));
    let unapproved = f.report(1);
    assert_eq!(unapproved["violations"][0]["rule"], "cycle");
    assert_eq!(unapproved["edges"][0]["literal_self_dev"], true);
    assert!(unapproved["edges"][0]["alias"].is_null());

    let exemption = r#"{ from = "panel", to = "panel", kind = "dev", manifest = "api/panel/Cargo.toml", line = 6 }"#;
    f.write(POLICY, &policy(exemption));
    let approved = f.report(0);
    assert_eq!(approved["summary"]["conforms"], true);
    assert_eq!(approved["edges"], unapproved["edges"]);

    f.write(
        POLICY,
        &policy(&exemption.replace("line = 6", r#"line = 6, alias = "panel_test""#)),
    );
    let alias_mismatch = f.report(1);
    assert_eq!(alias_mismatch["violations"], unapproved["violations"]);

    // Cargo uses the library target for the self-edge, even with an alias.
    let declaration = r#"[lib]
name = "display"
[features]
extra = []
[dev-dependencies]
panel-test = { package = "panel", path = ".", features = ["extra"], default-features = false }
"#;
    f.package("api/panel", "panel", declaration);
    let exact = r#"{ from = "panel", to = "panel", kind = "dev", manifest = "api/panel/Cargo.toml", line = 10, alias = "panel-test", requested = ["extra"], no_default_features = true }"#;
    f.write(POLICY, &policy(""));
    let unapproved = f.report(1);
    let edge = &unapproved["edges"][0];
    assert_eq!(edge["alias"], "panel-test");
    assert_eq!(edge["line"], 10);
    assert_eq!(edge["resolved"], true);
    assert_eq!(edge["all_features"], true);
    assert_eq!(edge["literal_self_dev"], true);
    assert_eq!(unapproved["violations"][0]["rule"], "cycle");
    f.write(POLICY, &policy(exact));
    let approved = f.report(0);
    assert_eq!(approved["edges"], unapproved["edges"]);
    assert_eq!(approved["summary"]["conforms"], true);
    for (old, wrong) in [
        ("panel-test", "panel_test"),
        ("panel-test", "display"),
        ("line = 10", "line = 9"),
        ("requested = [\"extra\"]", "requested = []"),
        ("no_default_features = true", "no_default_features = false"),
    ] {
        f.write(POLICY, &policy(&exact.replace(old, wrong)));
        assert_eq!(f.report(1)["violations"], unapproved["violations"]);
    }

    f.write(POLICY, &policy(exact));
    for other in [
        r#"panel = { path = "." }"#,
        r#"another = { package = "panel", path = "." }"#,
    ] {
        f.package("api/panel", "panel", &format!("{declaration}{other}\n"));
        let refused = f.run("check", 2);
        assert!(refused.stdout.is_empty());
        assert!(String::from_utf8_lossy(&refused.stderr).contains("ambiguous"));
    }
    for changed in [
        declaration.replace(
            "[dev-dependencies]",
            "[target.'cfg(unix)'.dev-dependencies]",
        ),
        declaration.replace("path = \".\"", "path = \"./\""),
    ] {
        f.package("api/panel", "panel", &changed);
        let refused = f.run("check", 2);
        assert!(refused.stdout.is_empty());
        assert!(String::from_utf8_lossy(&refused.stderr).contains("unresolved local declaration"));
    }

    // A different owner keeps its alias binding, even for the same package.
    f.write(
        "api/Cargo.toml",
        "[workspace]\nresolver = \"2\"\nmembers = [\"panel\", \"reader\"]\n",
    );
    f.package(
        "api/panel",
        "panel",
        "[dev-dependencies]\npanel-test = { package = \"panel\", path = \".\" }\n",
    );
    f.package(
        "api/reader",
        "reader",
        "[dev-dependencies]\npanel-test = { package = \"panel\", path = \"../panel\" }\n",
    );
    f.write(
        "api/Cargo.lock",
        "version = 4\n\n[[package]]\nname = \"panel\"\nversion = \"1.0.0\"\ndependencies = [\"panel\"]\n\n[[package]]\nname = \"reader\"\nversion = \"1.0.0\"\ndependencies = [\"panel\"]\n",
    );
    let approval = exemption.replace("line = 6", r#"line = 6, alias = "panel-test""#);
    f.write(
        POLICY,
        &format!(
            r#"{}[[packages]]
id = "reader"
name = "reader"
manifest = "api/reader/Cargo.toml"
service = "observatory"
layer = "helper"
allow = []
"#,
            policy(&approval)
        ),
    );
    let report = f.report(1);
    assert_eq!(report["summary"]["new"], 1);
    assert_eq!(report["violations"][0]["rule"], "helper-edge");
    assert_eq!(report["violations"][0]["from"], "reader");
    assert_eq!(report["edges"][0]["literal_self_dev"], true);
    assert_eq!(report["edges"][1]["literal_self_dev"], false);
    for edge in report["edges"].as_array().unwrap() {
        assert_eq!(edge["alias"], "panel-test");
        assert_eq!(edge["resolved"], true);
        assert_eq!(edge["all_features"], true);
    }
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
         [services]\norchard = { direct_edge_rule = \"helper-edge\" }\n\
         [directions]\npublic = [\"core\"]\ncore = [\"adapter\"]\nadapter = []\n",
    );
    for (name, layer) in [
        ("api1", "public"),
        ("core2", "core"),
        ("adapter3", "adapter"),
    ] {
        policy.push_str(&format!(
            "\n[[packages]]\nid = {name:?}\nname = {name:?}\nmanifest = \"api/{name}/Cargo.toml\"\n\
             service = \"orchard\"\nlayer = {layer:?}\nallow = []\n"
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

#[test]
fn integration_targets_are_unpublished_enabled_tests() {
    let f = Fixture::empty("integration-targets");
    f.write(
        "api/Cargo.toml",
        "[workspace]\nresolver = \"2\"\nmembers = [\"provider\", \"tests/integration\"]\n",
    );
    f.package("api/provider", "provider", "");
    f.lock("provider", false);
    f.write(
        POLICY,
        r#"schema_version = 1
isolated_services = []
runtime_wire = []
schema_prefixes = []
[directions]
[[packages]]
id = "caller"
name = "caller"
manifest = "api/tests/integration/Cargo.toml"
service = "integration"
layer = "integration"
allow = ["provider"]
[[packages]]
id = "provider"
name = "provider"
manifest = "api/provider/Cargo.toml"
service = "shared"
layer = "helper"
allow = []
"#,
    );
    let manifest = "api/tests/integration/Cargo.toml";
    let valid = r#"[package]
name = "caller"
version = "1.0.0"
edition = "2021"
publish = false
[features]
extra = []
[[test]]
name = "check"
path = "contract.rs"
[dev-dependencies]
provider = { path = "../../provider" }
"#;
    f.write("api/tests/integration/contract.rs", "#[test] fn live() {}");
    f.write(manifest, valid);
    assert_eq!(f.report(0)["summary"]["conforms"], true);
    for bad in [
        valid.replace("publish = false", "publish = true"),
        valid.replace("[dev-dependencies]", "[dependencies]"),
        valid.replace("[dev-dependencies]", "[build-dependencies]"),
        valid.replace("[dev-dependencies]", "test = false\n[dev-dependencies]"),
        valid.replace(
            "[dev-dependencies]",
            "required-features = [\"extra\"]\n[dev-dependencies]",
        ),
        valid.replace("contract.rs", "../../provider/src/lib.rs"),
    ] {
        f.write(manifest, &bad);
        let result = f.run("check", 2);
        let detail = String::from_utf8_lossy(&result.stderr);
        assert!(
            detail.contains("integration test targets") || detail.contains("non-dev dependency"),
            "{detail}"
        );
    }
    f.write(manifest, valid);
    f.write("api/tests/integration/src/lib.rs", "");
    let result = f.run("check", 2);
    assert!(String::from_utf8_lossy(&result.stderr).contains("integration test targets"));
}

#[test]
fn integration_test_package_eligibility_and_isolation_are_enforced_end_to_end() {
    let f = Fixture::empty("integration-suite");
    f.write(
        "api/Cargo.toml",
        r#"[workspace]
resolver = "2"
members = ["crates/am", "crates/eg", "crates/rt", "crates/unlisted", "tests/integration"]

[workspace.dependencies]
am = { path = "crates/am" }
"#,
    );
    f.package("api/crates/am", "am", "");
    f.package("api/crates/eg", "eg", "");
    f.package("api/crates/rt", "rt", "");
    f.package("api/crates/unlisted", "unlisted", "");
    f.write("api/tests/integration/services.rs", "");
    let write_suite = |extra_pkg: &str, extra_targets: &str, deps: &str| {
        f.write(
            "api/tests/integration/Cargo.toml",
            &format!(
                "[package]\nname = \"suite\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\
                 {extra_pkg}\nautotests = false\n\n[[test]]\nname = \"services\"\n\
                 path = \"services.rs\"\n{extra_targets}\n{deps}"
            ),
        );
    };
    let write_lock = |suite_deps: &str, am_deps: &str| {
        f.write(
            "api/Cargo.lock",
            &format!(
                "version = 4\n\n\
                 [[package]]\nname = \"am\"\nversion = \"1.0.0\"\ndependencies = {am_deps}\n\n\
                 [[package]]\nname = \"eg\"\nversion = \"1.0.0\"\n\n\
                 [[package]]\nname = \"rt\"\nversion = \"1.0.0\"\n\n\
                 [[package]]\nname = \"unlisted\"\nversion = \"1.0.0\"\n\n\
                 [[package]]\nname = \"suite\"\nversion = \"1.0.0\"\ndependencies = {suite_deps}\n"
            ),
        );
    };
    let base_policy = r#"schema_version = 1
isolated_services = [["orchard", "nursery"], ["runtime", "nursery"]]
runtime_wire = []
schema_prefixes = []
[services]
orchard = { direct_edge_rule = "helper-edge" }
nursery = { direct_edge_rule = "gateway-tier" }
[directions]
layer1 = ["layer2"]
layer2 = []
[[packages]]
id = "am"
name = "am"
manifest = "api/crates/am/Cargo.toml"
service = "orchard"
layer = "binary"
allow = []
[[packages]]
id = "eg"
name = "eg"
manifest = "api/crates/eg/Cargo.toml"
service = "nursery"
layer = "binary"
allow = []
[[packages]]
id = "rt"
name = "rt"
manifest = "api/crates/rt/Cargo.toml"
service = "runtime"
layer = "layer4"
allow = []
[[packages]]
id = "unlisted"
name = "unlisted"
manifest = "api/crates/unlisted/Cargo.toml"
service = "orchard"
layer = "helper"
allow = []
[[packages]]
id = "suite"
name = "suite"
manifest = "api/tests/integration/Cargo.toml"
service = "integration"
layer = "integration"
allow = ["am", "eg"]
"#;
    f.write(POLICY, base_policy);

    // Valid unpublished test-only suite under api/tests/integration with explicit dev-deps
    //    (mixing inherited workspace=true and explicit path) conforms.
    let valid_deps = "[dev-dependencies]\nam.workspace = true\neg.path = \"../../crates/eg\"\n";
    write_suite("publish = false", "", valid_deps);
    write_lock("[\"am\", \"eg\"]", "[]");
    let clean = f.report(0);
    assert_eq!(clean["summary"]["conforms"], true);
    assert_eq!(clean["violations"], serde_json::json!([]));

    // Unlisted dev-dependency is refused as helper-edge.
    write_suite(
        "publish = false",
        "",
        &format!("{valid_deps}unlisted.path = \"../../crates/unlisted\"\n"),
    );
    write_lock("[\"am\", \"eg\", \"unlisted\"]", "[]");
    let unlisted = f.report(1);
    assert_eq!(unlisted["violations"][0]["rule"], "helper-edge");
    assert_eq!(unlisted["violations"][0]["to"], "unlisted");

    // Dev-dependency on runtime crate is refused as runtime-isolation.
    write_suite(
        "publish = false",
        "",
        &format!("{valid_deps}rt.path = \"../../crates/rt\"\n"),
    );
    write_lock("[\"am\", \"eg\", \"rt\"]", "[]");
    let rt_err = f.report(1);
    assert_eq!(rt_err["violations"][0]["rule"], "runtime-isolation");
    assert_eq!(rt_err["violations"][0]["to"], "rt");

    // Direct service-to-service dev-dependency still triggers service-isolation.
    write_suite("publish = false", "", valid_deps);
    f.package(
        "api/crates/am",
        "am",
        "[dev-dependencies]\neg.path = \"../eg\"\n",
    );
    write_lock("[\"am\", \"eg\"]", "[\"eg\"]");
    let iso = f.report(1);
    assert_eq!(iso["violations"][0]["rule"], "service-isolation");
    f.package("api/crates/am", "am", "");
    write_lock("[\"am\", \"eg\"]", "[]");

    // Eligibility failures exit 2: omitted publish, registry publish, test=false,
    //    required-features, src_path escape, lib target, build.rs, non-dev dep (even inactive target).
    write_suite("", "", valid_deps);
    assert!(f.run("check", 2).stdout.is_empty());

    write_suite("publish = [\"custom\"]", "", valid_deps);
    assert!(f.run("check", 2).stdout.is_empty());

    write_suite("publish = false", "test = false\n", valid_deps);
    assert!(f.run("check", 2).stdout.is_empty());

    write_suite(
        "publish = false",
        "required-features = [\"slow\"]\n",
        &format!("[features]\nslow = []\n{valid_deps}"),
    );
    assert!(f.run("check", 2).stdout.is_empty());

    f.write(
        "api/tests/integration/Cargo.toml",
        &format!(
            "[package]\nname = \"suite\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\
             publish = false\nautotests = false\n\n[[test]]\nname = \"escape\"\n\
             path = \"../../crates/am/src/lib.rs\"\n\n{valid_deps}"
        ),
    );
    assert!(f.run("check", 2).stdout.is_empty());

    write_suite(
        "publish = false",
        "\n[lib]\npath = \"services.rs\"\n",
        valid_deps,
    );
    assert!(f.run("check", 2).stdout.is_empty());

    f.write("api/tests/integration/build.rs", "fn main() {}\n");
    write_suite("publish = false", "", valid_deps);
    assert!(f.run("check", 2).stdout.is_empty());
    fs::remove_file(f.0.join("api/tests/integration/build.rs")).unwrap();

    // Inactive target normal dependency in suite is rejected.
    write_suite(
        "publish = false",
        "",
        &format!(
            "{valid_deps}\n[target.'cfg(target_os = \"linux\")'.dependencies]\nam.path = \"../../crates/am\"\n"
        ),
    );
    assert!(f.run("check", 2).stdout.is_empty());

    // [[bin]] target in suite is rejected.
    write_suite(
        "publish = false",
        "\n[[bin]]\nname = \"suite-bin\"\npath = \"services.rs\"\n",
        valid_deps,
    );
    assert!(f.run("check", 2).stdout.is_empty());

    // Symlinked test src_path escaping package directory is rejected.
    #[cfg(unix)]
    {
        let link = f.0.join("api/tests/integration/escape_link.rs");
        std::os::unix::fs::symlink(f.0.join("api/crates/am/src/lib.rs"), &link).unwrap();
        f.write(
            "api/tests/integration/Cargo.toml",
            &format!(
                "[package]\nname = \"suite\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\
                 publish = false\nautotests = false\n\n[[test]]\nname = \"escape\"\n\
                 path = \"escape_link.rs\"\n\n{valid_deps}"
            ),
        );
        assert!(f.run("check", 2).stdout.is_empty());
        fs::remove_file(link).unwrap();
    }

    // Wrong service role for a test-only package under api/tests/integration is rejected.
    write_suite("publish = false", "", valid_deps);
    f.write(
        POLICY,
        &base_policy.replace(
            "service = \"integration\"\nlayer = \"integration\"",
            "service = \"orchard\"\nlayer = \"helper\"",
        ),
    );
    assert!(f.run("check", 2).stdout.is_empty());

    // Putting "integration" in [directions] is rejected (no blanket layer grants)!
    f.write(
        POLICY,
        &base_policy.replace("layer2 = []", "layer2 = []\nintegration = [\"layer1\"]"),
    );
    assert!(f.run("check", 2).stdout.is_empty());
}
