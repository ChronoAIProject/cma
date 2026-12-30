use cma_conversation_service::command_entry;

verus! {

pub fn channel_refusal_precedes_command_authority(channel: bool, first_message: bool) {
    let decision = command_entry(channel, first_message);
    let refused = command_entry(true, true);
    let startup = command_entry(false, true);
    let ordinary = command_entry(false, false);
    assert((decision is FirstMessage ==> !channel && first_message) && refused is RefuseChannel && startup is FirstMessage && ordinary is ResourceAuthority); // checks command_entry_rule with channel_refusal_precedes_command_authority in command_entry_refuses_channel_before_first_message
}

} // verus!
