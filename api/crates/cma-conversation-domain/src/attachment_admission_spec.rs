use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn attachment_size_rule(bytes: usize, fits: bool) -> bool {
    fits <==> bytes <= 20_971_520
}

pub open spec fn attachment_key_rule(key: &str, valid: bool) -> bool {
    let bytes = key.spec_bytes();
    valid <==> 0 < bytes.len() <= 255 && forall |i: int| 0 <= i < bytes.len() ==> 0x21 <= #[trigger] bytes[i] <= 0x7e
}

pub open spec fn attachment_digit(byte: u8) -> bool {
    (0x30 <= byte <= 0x39) || (0x61 <= byte <= 0x66)
}

pub open spec fn attachment_id_rule(id: &str, valid: bool) -> bool {
    let bytes = id.spec_bytes();
    valid <==> bytes.len() == 68 && bytes[0] == 0x61 && bytes[1] == 0x74 && bytes[2] == 0x74 && bytes[3] == 0x5f
        && forall |i: int| 4 <= i < bytes.len() ==> attachment_digit(#[trigger] bytes[i])
}

pub open spec fn media_type_byte(byte: u8) -> bool {
    (0x61 <= byte <= 0x7a) || (0x41 <= byte <= 0x5a) || (0x30 <= byte <= 0x39) || byte == 0x21 || byte == 0x23
        || byte == 0x24 || byte == 0x26 || byte == 0x5e || byte == 0x5f || byte == 0x2e || byte == 0x2b || byte == 0x2d
}

/// The slash splits these bytes into two nonempty names.
pub open spec fn media_type_split(bytes: Seq<u8>, slash: int) -> bool {
    0 < slash < bytes.len() - 1 && bytes[slash] == 0x2f
        && forall |i: int| 0 <= i < bytes.len() && i != slash ==> media_type_byte(#[trigger] bytes[i])
}

pub open spec fn media_type_rule(value: &str, valid: bool) -> bool {
    valid <==> value.spec_bytes().len() <= 127
        && exists |slash: int| #[trigger] media_type_split(value.spec_bytes(), slash)
}

/// The first bytes of a media type, with the slash seen so far.
pub open spec fn media_type_prefix(bytes: Seq<u8>, end: int, slash: Option<usize>) -> bool {
    match slash {
        Some(at) => 0 < at < end && at + 1 < bytes.len() && bytes[at as int] == 0x2f
            && forall |i: int| 0 <= i < end && i != at ==> media_type_byte(#[trigger] bytes[i]),
        None => forall |i: int| 0 <= i < end ==> media_type_byte(#[trigger] bytes[i]),
    }
}

pub open spec fn attachment_target_rule(
    sandbox: bool, workspace: bool, worktree: bool, agent: AgentState, ending: bool, ready: bool,
) -> bool {
    ready <==> (agent is Ready || agent is Working || agent is WaitingApproval) && !ending && sandbox && workspace
        && worktree
}

pub open spec fn attachment_runtime_rule(
    same_boot: bool, installed: bool, credential: bool, restoring: bool, ready: bool,
) -> bool {
    ready <==> !restoring && credential && installed && same_boot
}

}
