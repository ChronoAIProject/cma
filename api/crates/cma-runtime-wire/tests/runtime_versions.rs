use cma_runtime_wire::runtime_versions::{
    RUNTIME_BOOTSTRAP_VERSION, RUNTIME_BOOTSTRAP_VERSION_LABEL, RUNTIME_CONTRACT_VERSION,
    RUNTIME_HOME_LAYOUT_VERSION,
};

#[path = "../build/runtime_versions.rs"]
mod generator;

const DECLARATION: &str = include_str!("../runtime-versions.json");

#[test]
fn generated_constants_match_the_declaration() {
    let source = DECLARATION;
    let value: serde_json::Value = serde_json::from_str(source).unwrap();
    assert_eq!(value["runtime_contract"], RUNTIME_CONTRACT_VERSION);
    assert_eq!(value["bootstrap"], RUNTIME_BOOTSTRAP_VERSION.to_string());
    assert_eq!(value["bootstrap"], RUNTIME_BOOTSTRAP_VERSION_LABEL);
    assert_eq!(value["home_layout"], RUNTIME_HOME_LAYOUT_VERSION);
    let validated = generator::parse(source).unwrap();
    assert_eq!(validated.runtime_contract, RUNTIME_CONTRACT_VERSION);
    assert_eq!(validated.bootstrap, RUNTIME_BOOTSTRAP_VERSION_LABEL);
    assert_eq!(validated.home_layout, RUNTIME_HOME_LAYOUT_VERSION);
}

#[test]
fn malformed_or_ambiguous_versions_refuse_generation() {
    let source = DECLARATION;
    for bad in [
        source.replace("\"4\"", "4"),
        source.replace("\"4\"", "\"04\""),
        source.replace("\"4\"", "\"0\""),
        source.replace("\"4\"", "\"65536\""),
        source.replace("\"4\"", "\"4\\n\""),
        source.replace("versions-v1", "versions-v2"),
        source.replace("\"home_layout\":", "\"unknown\":"),
        source.replace("\"bootstrap\": \"1\",", ""),
        source.replace(
            "\"home_layout\": \"2\"",
            "\"home_layout\": \"2\", \"home_layout\": \"3\"",
        ),
        " ".repeat(1025),
    ] {
        assert!(generator::parse(&bad).is_err());
    }
}
