use cma_operation_runner::fenced_timeout::start_agent_tool_publication::*;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn check_numbered_tool_read() {
    let requested = 7u64;
    let different = 8u64;
    let equal = |left: &u64, right: &u64| -> (same: bool)
        ensures same == (*left == *right) { *left == *right };
    let missing = numbered_tool_read(None, &requested, None, equal, None, None, None, false);
    let read = numbered_tool_read(Some(AgentStatus::Starting), &requested, None, equal,
        None, None, Some("confirmed"), false);
    let drift = numbered_tool_read(Some(AgentStatus::Starting), &requested, Some(&different), equal,
        None, None, Some("confirmed"), false);
    let hash = numbered_tool_read(Some(AgentStatus::Starting), &requested, Some(&requested), equal,
        None, None, Some("confirmed"), false);
    let stale = numbered_tool_read(Some(AgentStatus::Starting), &requested, Some(&requested), equal,
        Some(false), None, Some("confirmed"), false);
    let initial = numbered_tool_read(Some(AgentStatus::Starting), &requested, Some(&requested), equal,
        Some(true), None, Some("confirmed"), false);
    let retained = numbered_tool_read(Some(AgentStatus::Ready), &requested, Some(&requested), equal,
        Some(true), None, Some("confirmed"), false);
    let setup = numbered_tool_read(Some(AgentStatus::Ready), &requested, Some(&requested), equal,
        Some(true), Some("requested"), Some("confirmed"), true);
    assert(missing is Refuse && read is ReadOptions && drift is Refuse && hash is ReadDigest && stale is Refuse);
    assert(retained matches NumberedToolRead::Publication(value) && value == Some("confirmed"));
    assert(setup matches NumberedToolRead::Setup(value) && value == Some("requested"));
    assert(initial matches NumberedToolRead::Publication(value) && value is None); // checks numbered_tool_read_result with start_agent_tool_publication_client::check_numbered_tool_read in start_agent_tool_publication::numbered_tool_reads_preserve_options_digest_and_conversation_order
}

pub fn check_tool_agent_conversation() {
    proof {
        reveal_strlit("live");
        reveal_strlit("foreign");
    }
    let missing = tool_agent_conversation(None, None, false);
    let skipped = tool_agent_conversation(Some(Some("live")), None, true);
    let uninstalled = tool_agent_conversation(Some(None), Some("live"), false);
    let changed = tool_agent_conversation(Some(Some("foreign")), Some("live"), false);
    let published = tool_agent_conversation(Some(Some("live")), Some("live"), true);
    let missing_publication = tool_agent_conversation(Some(None), Some("live"), true);
    assert(!missing && skipped && uninstalled && !changed && published);
    assert(!missing_publication); // checks tool_agent_conversation_result with start_agent_tool_publication_client::check_tool_agent_conversation in start_agent_tool_publication::tool_conversation_requires_exact_live_publication_when_requested
}

proof fn numbered_tool_read_has_one_answer<'a, 'opts, Options, Eq: FnOnce(&'opts Options, &'opts Options) -> bool>(
    status: Option<AgentStatus>, requested_options: &'opts Options, options: Option<&'opts Options>,
    equal: Eq, digest: Option<bool>, requested: Option<&'a str>, confirmed: Option<&'a str>,
    setup: bool, first: NumberedToolRead<'a>, second: NumberedToolRead<'a>,
)
    requires numbered_options_comparable(requested_options, options, equal),
        numbered_tool_read_result(status, requested_options, options, equal, digest, requested, confirmed, setup, first),
        numbered_tool_read_result(status, requested_options, options, equal, digest, requested, confirmed, setup, second),
    ensures first == second,
{}

}
