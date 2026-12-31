use cma_conversation_domain::agent_interface_capabilities::AgentInterfaceCapabilities;
use cma_sandbox_domain::capabilities::{RuntimeCapabilities, RuntimeCapability};

#[test]
fn capability_advertisements_require_the_exact_runtime_grants() {
    use RuntimeCapability::{Conversation, Interrupt, Resources, Snapshot, Steer, Usage};

    let cases: &[(&[RuntimeCapability], bool, bool, bool)] = &[
        (&[], false, false, false),
        (&[Steer], false, false, false),
        (&[Interrupt], false, false, false),
        (&[Steer, Interrupt], false, false, false),
        (&[Conversation], true, false, false),
        (&[Conversation, Steer], true, true, false),
        (&[Conversation, Interrupt], true, false, true),
        (&[Conversation, Steer, Interrupt], true, true, true),
    ];
    for &(advertised, conversation, steer, interrupt) in cases {
        for mask in 0..8 {
            let unrelated = [Snapshot, Usage, Resources]
                .into_iter()
                .enumerate()
                .filter_map(|(index, capability)| (mask & (1 << index) != 0).then_some(capability));
            let runtime = RuntimeCapabilities::new(advertised.iter().copied().chain(unrelated));
            let interface = AgentInterfaceCapabilities::from_runtime(&runtime);
            assert_eq!(
                serde_json::to_value(interface).unwrap(),
                serde_json::json!({
                    "schema_versions": [1],
                    "text_input": conversation,
                    "attachment_input": false,
                    "tool_events": conversation,
                    "approval_control": conversation,
                    "steer": steer,
                    "interrupt": interrupt,
                    "durable_event_replay": true,
                    "durable_text_deltas": false,
                    "busy_message_queue": conversation,
                }),
                "advertised {advertised:?}, unrelated capability mask {mask}",
            );
        }
    }
}

#[test]
fn runtime_capabilities_preserve_tags_and_the_first_missing_grant() {
    use RuntimeCapability::{Conversation, Interrupt, Resources, Snapshot, Steer, Usage};

    let runtime: RuntimeCapabilities =
        serde_json::from_str(r#"["usage","conversation","usage"]"#).unwrap();
    assert_eq!(
        serde_json::to_string(&runtime).unwrap(),
        r#"["conversation","usage"]"#
    );
    assert_eq!(runtime.require([Conversation, Usage]), Ok(()));
    assert_eq!(
        runtime.require([Conversation, Steer, Interrupt]),
        Err(Steer)
    );
    assert_eq!(
        runtime.require([Conversation, Resources, Snapshot]),
        Err(Resources)
    );
}
