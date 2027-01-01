use cma_conversation_types::sandbox::agent_io::checked::{
    authority_prefix, guild_authority_suffix, startup_authority_present, startup_operation_suffix,
};

verus! {

pub fn check_authority_prefix() {
    let empty = authority_prefix(b"original", b"");
    assert(empty); // checks authority_prefix_rule with check_authority_prefix in boundary::scopes::retained_command_authority_preserves_namespace_and_suffix

}

pub fn check_startup_operation_suffix() {
    proof {
        reveal_strlit("agent-startup:");
    }
    let startup = "agent-startup:";
    let truncated = startup_operation_suffix(startup.as_bytes());
    assert(truncated.is_none()); // checks startup_operation_suffix_rule with check_startup_operation_suffix in boundary::scopes::retained_command_authority_preserves_namespace_and_suffix
}

pub fn check_guild_authority_suffix() {
    proof {
        reveal_strlit("guild-launch:");
    }
    let text = "guild-launch:".as_bytes();
    let valid = guild_authority_suffix(text);
    assert(valid == Some(text.len())); // checks guild_authority_suffix_rule with check_guild_authority_suffix in boundary::scopes::retained_command_authority_preserves_namespace_and_suffix
}

pub fn check_startup_authority_present() {
    proof {
        reveal_strlit("agent-startup:");
    }
    let empty = startup_authority_present("agent-startup:".as_bytes());
    assert(empty); // checks startup_authority_present_rule with check_startup_authority_present in boundary::scopes::retained_command_authority_preserves_namespace_and_suffix
}

}
