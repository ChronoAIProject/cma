use cma_conversation_domain::agent_environment::{
    environment_digest_input, AgentEnvironment, EnvironmentAvailability, EnvironmentFeature,
    EnvironmentRuntime, RuntimeIncarnationFields,
};
use cma_types::AgentId;

struct Runtime(Option<RuntimeIncarnationFields<'static>>);

impl EnvironmentRuntime for Runtime {
    fn environment_runtime(&self) -> Option<RuntimeIncarnationFields<'_>> {
        self.0
    }
}

fn runtime(boot: Option<&'static str>, generation: Option<u64>) -> Runtime {
    Runtime(Some(RuntimeIncarnationFields { boot, generation }))
}

#[test]
fn environment_features_preserve_scope_and_refusals() {
    let allowed = EnvironmentFeature::history(true, "recorded_output_only");
    assert_eq!(allowed.state, EnvironmentAvailability::Available);
    assert_eq!(allowed.reason, "recorded_output_only");
    assert_eq!(allowed.scope, "agent_turn_history");
    assert!(!allowed.writable);

    let refused = EnvironmentFeature::history(false, "recorded_output_only");
    assert_eq!(refused.state, EnvironmentAvailability::Forbidden);
    assert_eq!(refused.reason, "view_history_required");
    assert_eq!(refused.scope, "agent_turn_history");
    assert!(!refused.writable);

    let unsupported = EnvironmentFeature::unsupported();
    assert_eq!(unsupported.state, EnvironmentAvailability::Unsupported);
    assert_eq!(unsupported.reason, "not_supported_by_contract");
    assert_eq!(unsupported.scope, "none");
    assert!(!unsupported.writable);
}

#[test]
fn environment_identity_requires_both_runtime_coordinates() {
    let agent = AgentId("agt_fixture".into());
    let generation = 0x0102_0304_0506_0708;
    let input =
        environment_digest_input("agt_fixture", runtime(Some("启动"), Some(generation)).0).unwrap();
    assert_eq!(input.prefix, b"cma-agent-environment-v1\0");
    assert_eq!(input.agent, b"agt_fixture");
    assert_eq!(input.separator, [0]);
    assert_eq!(input.generation, generation.to_be_bytes());
    assert_eq!(input.boot, "启动".as_bytes());
    assert_eq!(
        AgentEnvironment::incarnation(&agent, &runtime(Some("启动"), Some(generation))).as_deref(),
        Some("755ce09f01f1b4dbefea3642aaac6ee579264da661eabed37c42b2a3db0e3f74")
    );
    for generation in [0, 255, 256, 65_535, 1 << 32, u64::MAX - 1, u64::MAX] {
        let input = environment_digest_input("agt_fixture", runtime(Some("b"), Some(generation)).0)
            .unwrap();
        assert_eq!(input.generation, generation.to_be_bytes());
    }
    for unknown in [
        Runtime(None),
        runtime(None, Some(0)),
        runtime(Some("启动"), None),
        runtime(None, None),
    ] {
        assert_eq!(AgentEnvironment::incarnation(&agent, &unknown), None);
    }
}
