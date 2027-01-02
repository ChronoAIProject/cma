use cma_operation_runner::fenced_timeout::start_agent_tool_publication::*;
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn numbered_tool_reads_preserve_options_digest_and_conversation_order() {
    use NumberedToolRead::*;
    let select = |status, options, digest, requested, setup| {
        numbered_tool_read(
            status,
            &7u64,
            options,
            PartialEq::eq,
            digest,
            requested,
            Some("confirmed"),
            setup,
        )
    };
    let starting = Some(AgentStatus::Starting);
    let ready = Some(AgentStatus::Ready);
    assert_eq!(select(None, None, None, None, false), Refuse);
    assert_eq!(select(starting, None, None, None, false), ReadOptions);
    assert_eq!(select(starting, Some(&8), None, None, false), Refuse);
    assert_eq!(select(starting, Some(&7), None, None, false), ReadDigest);
    assert_eq!(select(starting, Some(&7), Some(false), None, false), Refuse);
    assert_eq!(
        select(starting, Some(&7), Some(true), None, false),
        Publication(None)
    );
    assert_eq!(
        select(ready, Some(&7), Some(true), None, false),
        Publication(Some("confirmed"))
    );
    assert_eq!(
        select(ready, Some(&7), Some(true), Some("requested"), true),
        Setup(Some("requested"))
    );
}

#[test]
fn tool_conversation_requires_exact_live_publication_when_requested() {
    assert!(!tool_agent_conversation(None, None, false));
    assert!(tool_agent_conversation(Some(Some("live")), None, true));
    assert!(tool_agent_conversation(Some(None), Some("live"), false));
    assert!(!tool_agent_conversation(Some(None), Some("live"), true));
    assert!(tool_agent_conversation(
        Some(Some("live")),
        Some("live"),
        true
    ));
    assert!(!tool_agent_conversation(
        Some(Some("foreign")),
        Some("live"),
        false
    ));
}
