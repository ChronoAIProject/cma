use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn startup_namespace() -> Seq<u8> {
    "agent-startup:".spec_bytes()
}

pub open spec fn guild_namespace() -> Seq<u8> {
    "guild-launch:".spec_bytes()
}

pub open spec fn authority_prefix_rule(
    authority: Seq<u8>, prefix: Seq<u8>, result: bool,
) -> bool {
    let matches = prefix.len() <= authority.len()
        && (forall|i: int| 0 <= i < prefix.len() ==> authority[i] == prefix[i]);
    result == matches
}

pub open spec fn lower_hex_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn guild_authority_suffix_rule(authority: Seq<u8>, result: Option<usize>) -> bool {
    &&& (result.is_some() <==> authority_prefix_rule(authority, guild_namespace(), true))
    &&& (result matches Some(offset) ==> offset == guild_namespace().len())
}

pub open spec fn startup_authority_present_rule(authority: Seq<u8>, result: bool) -> bool {
    authority_prefix_rule(authority, startup_namespace(), result)
}

pub open spec fn startup_operation_suffix_rule(authority: Seq<u8>, result: Option<usize>) -> bool {
    let prefix = startup_namespace();
    let start = prefix.len();
    let valid = authority_prefix_rule(authority, prefix, true)
        && authority.len() == start + 64
        && (forall|i: int| start <= i < authority.len() ==> lower_hex_byte(authority[i]));
    &&& (result.is_some() <==> valid)
    &&& (result matches Some(offset) ==> offset == start)
}

}
