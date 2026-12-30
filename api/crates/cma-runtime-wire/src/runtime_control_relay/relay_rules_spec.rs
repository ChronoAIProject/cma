use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn legacy_relay_prefix() -> Seq<u8> {
    b"/usr/bin/python3\0-I\0-u\0-c\0"@
}

pub open spec fn native_relay_command() -> Seq<u8> {
    b"/usr/local/bin/layer4-runtime\0--relay\x009090\0"@
}

pub open spec fn legacy_command_framing(bytes: Seq<u8>) -> bool {
    let prefix = legacy_relay_prefix();
    &&& bytes.len() > prefix.len()
    &&& bytes.take(prefix.len() as int) == prefix
    &&& bytes.last() == 0
    &&& forall |i: int| prefix.len() <= i < bytes.len() - 1 ==> #[trigger] bytes[i] != 0
}

pub open spec fn relay_arguments_rule(bytes: Seq<u8>, result: RelayArguments<'_>) -> bool {
    match result {
        RelayArguments::Native => bytes == native_relay_command(),
        RelayArguments::Legacy(script) => bytes != native_relay_command()
            && valid_legacy_relay_script(bytes, script@),
        RelayArguments::Rejected => bytes != native_relay_command() && !legacy_command_framing(bytes),
    }
}

pub open spec fn legacy_relay_rule(
    script: Seq<u8>, current: Seq<u8>, observed: Option<&[u8; 32]>, accepted: bool,
) -> bool {
    accepted == (script == current || match observed {
        Some(digest) => digest@ == RETAINED_SCRIPT_SHA256@[0]@ || digest@ == RETAINED_SCRIPT_SHA256@[1]@,
        None => false,
    })
}


pub open spec fn valid_legacy_relay_script(bytes: Seq<u8>, script: Seq<u8>) -> bool {
    legacy_command_framing(bytes)
        && script == bytes.subrange(legacy_relay_prefix().len() as int, bytes.len() - 1)
}

#[verifier::prophetic]
pub open spec fn relay_digest_ready<'a, F: FnOnce(&'a [u8]) -> [u8; 32]>(bytes: &'a [u8], hash: F) -> bool {
    forall |script: &'a [u8]| valid_legacy_relay_script(bytes@, script@)
        && script@ != SCRIPT.spec_bytes() ==> #[trigger] hash.requires((script,))
}

#[verifier::prophetic]
pub open spec fn relay_command_admission<'a, F: FnOnce(&'a [u8]) -> [u8; 32]>(
    bytes: &'a [u8], hash: F, accepted: bool,
) -> bool {
    if bytes@ == native_relay_command() {
        accepted
    } else if !legacy_command_framing(bytes@) {
        !accepted
    } else if valid_legacy_relay_script(bytes@, SCRIPT.spec_bytes()) {
        accepted
    } else {
        exists |script: &'a [u8], digest: [u8; 32]|
            #[trigger] valid_legacy_relay_script(bytes@, script@)
            && #[trigger] hash.ensures((script,), digest)
            && accepted == (digest@ == RETAINED_SCRIPT_SHA256@[0]@ || digest@ == RETAINED_SCRIPT_SHA256@[1]@)
    }
}

}
