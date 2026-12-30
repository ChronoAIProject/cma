verus! {

pub open spec fn command_entry_rule(channel: bool, first_message: bool, result: CommandEntry) -> bool {
    &&& result is RefuseChannel ==> channel
    &&& result is FirstMessage ==> !channel && first_message
    &&& result is ResourceAuthority ==> !channel && !first_message
}

} // verus!
