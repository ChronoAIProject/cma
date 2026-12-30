use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn command_fields_rule(
    command: BrowserControlCommand, context: bool, operation: bool,
    revision: bool, lease: bool, input: bool,
) -> bool {
    if command == BrowserControlCommand::Status {
        !(input || lease || revision)
    } else {
        context && operation && revision
            && (lease || command == BrowserControlCommand::Acquire)
            && input == (command == BrowserControlCommand::Input)
    }
}

pub open spec fn browser_control_id_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45
}

pub open spec fn browser_control_identifier_rule(bytes: Seq<u8>, maximum: usize) -> bool {
    1 <= bytes.len() <= maximum
        && forall |i: int| 0 <= i < bytes.len() ==> browser_control_id_byte(#[trigger] bytes[i])
}

}
