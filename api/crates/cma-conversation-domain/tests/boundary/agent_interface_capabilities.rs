use cma_conversation_domain::{AgentInterfaceCapabilities, AgentInterfaceCapabilitySource};

struct Grants {
    conversation: bool,
    steer: bool,
    interrupt: bool,
}

impl AgentInterfaceCapabilitySource for Grants {
    const SCHEMA_VERSION: u16 = 1;

    fn conversation(&self) -> bool {
        self.conversation
    }

    fn steer(&self) -> bool {
        self.steer
    }

    fn interrupt(&self) -> bool {
        self.interrupt
    }
}

#[test]
fn capability_advertisements_require_the_exact_runtime_grants() {
    for (conversation, steer, interrupt, advertised_steer, advertised_interrupt) in [
        (false, false, false, false, false),
        (false, true, false, false, false),
        (false, false, true, false, false),
        (false, true, true, false, false),
        (true, false, false, false, false),
        (true, true, false, true, false),
        (true, false, true, false, true),
        (true, true, true, true, true),
    ] {
        let grants = Grants {
            conversation,
            steer,
            interrupt,
        };
        assert_eq!(
            AgentInterfaceCapabilities::from_runtime(&grants),
            AgentInterfaceCapabilities {
                schema_versions: vec![1],
                text_input: conversation,
                attachment_input: false,
                tool_events: conversation,
                approval_control: conversation,
                steer: advertised_steer,
                interrupt: advertised_interrupt,
                durable_event_replay: true,
                durable_text_deltas: false,
                busy_message_queue: conversation,
            },
        );
    }
}
