use cma_sandbox_adapter::deployment_route_policy::*;

#[test]
fn managed_origin_and_reserved_environment_use_exact_inputs() {
    let reaches = ["chrono-llm", "unrelated", "chrono-llm-public"].map(String::from);
    let managed = "/api/v1/proxy/s/chrono-llm";
    assert_eq!(model_route(true, managed, &reaches), ModelRoute::Public);
    assert_eq!(model_route(true, managed, &reaches[..2]), ModelRoute::Private);
    assert_eq!(model_route(false, managed, &reaches), ModelRoute::Keep);
    assert_eq!(model_route(true, "/other", &reaches), ModelRoute::Keep);

    assert_eq!(environment_entry(true, b"", b""), EnvironmentEntry::Reserved);
    assert_eq!(environment_entry(false, b"CHRONO_NAME", b"\0"), EnvironmentEntry::Reserved);
    assert_eq!(environment_entry(false, b"NAME=OTHER", b"value"), EnvironmentEntry::Invalid);
    assert_eq!(environment_entry(false, b"NAME", b"value\0"), EnvironmentEntry::Invalid);
    assert_eq!(environment_entry(false, b"NAME", b"value"), EnvironmentEntry::Allowed);
}
