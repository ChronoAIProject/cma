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

#[test]
fn deployment_rendering_preserves_exact_fields_and_precedence() {
    use cma_sandbox_adapter::deployment_route_policy::*;
    use DeploymentImagePlan::*;
    assert_eq!(deployment_image_plan(Some("override"), "default", false, 0), Validate("override"));
    assert_eq!(deployment_image_plan(Some("override"), "default", true, 0), RejectGeneration);
    assert_eq!(deployment_image_plan(None, "default", false, 1), Use("default"));
    assert_eq!(deployment_image_plan(Some("override"), "default", true, 1), Use("override"));
    let environment = deployment_environment(DeploymentEnvironment {
        home: "/home/original", contract: "4", sandbox: "original-sandbox", generation: "11", reaches: "two,one",
        upstream: "selected-upstream", upstream_bind: "up-bind", wire_api: "api", platform: "selected-platform", platform_bind: "platform-bind",
    });
    assert_eq!(environment, [
        ("HOME", "/home/original"), ("TERM", "xterm-256color"), ("CHRONO_RUNTIME_CONTRACT", "4"),
        ("CHRONO_RUNTIME_HOME", "/home/original"), ("CHRONO_SANDBOX_ID", "original-sandbox"),
        ("CHRONO_RUNTIME_GENERATION", "11"), ("CHRONO_SANDBOX_REACHES", "two,one"),
        ("CHRONO_UPSTREAM_BASE_URL", "selected-upstream"), ("CHRONO_UPSTREAM_BIND", "up-bind"),
        ("CHRONO_UPSTREAM_WIRE_API", "api"), ("CHRONO_PLATFORM_BASE_URL", "selected-platform"),
        ("CHRONO_PLATFORM_PROXY_BIND", "platform-bind"),
    ]);
    assert!(deployment_managed_upstream(false));
    assert!(!deployment_managed_upstream(true));
    assert_eq!(deployment_timeout(Some(0), Some(10)), Some(0));
    assert_eq!(deployment_timeout(None, Some(10)), Some(10));
    assert_eq!(deployment_timeout(None, None), None);
    assert_eq!(deployment_transfer_directory(false, "/transfer"), None);
    assert_eq!(deployment_transfer_directory(true, "/transfer"), Some("/transfer"));
    assert_eq!(deployment_metadata_fields("s", "11", "image", "4"), [
        ("cma/sandbox", "s"), ("cma/runtime-generation", "11"), ("cma/image-sha256", "image"), ("cma/runtime-contract", "4"),
    ]);
    assert_eq!(deployment_overrides(&[("okay", "value"), ("CHRONO_RESERVED", "bad"), ("", "malformed")], |_| false),
        Err(DeploymentOverrideRefusal::Reserved(1)));
    assert_eq!(deployment_overrides(&[("okay", "value"), ("bad=name", "bad"), ("CHRONO_RESERVED", "bad")], |_| false),
        Err(DeploymentOverrideRefusal::Invalid(1)));
    assert_eq!(deployment_overrides(&[("existing", "value")], |_| true), Err(DeploymentOverrideRefusal::Reserved(0)));
    assert_eq!(deployment_overrides(&[("external", "value")], |_| false), Ok(()));

}
