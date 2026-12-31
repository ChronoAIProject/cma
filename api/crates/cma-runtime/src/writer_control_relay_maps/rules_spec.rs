use crate::enforcement::{bytes_at_rule, exact_bytes_rule};

verus! {

pub open spec fn writer_mapping_write_rule(perms: [u8; 4], writable: bool) -> bool {
    writable <==> perms@[1] == b'w'
}

pub open spec fn writer_mapping_exec_rule(perms: [u8; 4], executable: bool) -> bool {
    executable <==> perms@[2] == b'x'
}

pub open spec fn writer_mapping_file_rule(identity: MapIdentity, file: bool) -> bool {
    file <==> identity.2 > 0
}

pub open spec fn writer_mapping_unbacked_rule(identity: MapIdentity, unbacked: bool) -> bool {
    unbacked <==> identity == (0u64, 0u64, 0u64)
}

pub open spec fn writer_clean_path_rule(path: &[u8], valid: bool) -> bool {
    let absolute = path@.len() != 0 && path@[0] == b'/';
    let memory = bytes_at_rule(path@, b"/memfd:"@, 0, true);
    let deleted = bytes_at_rule(path@, b" (deleted)"@, path@.len() - b" (deleted)"@.len(), true);
    valid <==> absolute && !memory && !deleted
}

pub open spec fn writer_read_only_mapping_rule(identity: MapIdentity, perms: [u8; 4], path: &[u8], valid: bool) -> bool {
    valid <==> (identity.2 > 0 && perms@[1] != b'w' && writer_clean_path_rule(path, true))
}

pub open spec fn writer_mapping_anonymous_rule(identity: MapIdentity, path: &[u8], anonymous: bool) -> bool {
    anonymous <==> (path@.len() == 0 && identity == (0u64, 0u64, 0u64))
}

pub open spec fn writer_kernel_mapping_rule(identity: MapIdentity, path: &[u8], kernel: bool) -> bool {
    let specified_page = exact_bytes_rule(path@, b"[vdso]"@, true)
        || exact_bytes_rule(path@, b"[vsyscall]"@, true);
    kernel <==> (specified_page && identity == (0u64, 0u64, 0u64))
}

pub open spec fn writer_image_matches_rule(
    path: &[u8], identity: MapIdentity, mapped_path: &[u8], mapped_identity: MapIdentity, matched: bool,
) -> bool {
    matched <==> (exact_bytes_rule(path@, mapped_path@, true) && identity == mapped_identity)
}

pub open spec fn writer_file_mode_rule(uid: u32, mode: u32, allowed: bool) -> bool {
    allowed <==> (uid == 0 && mode & 0o020 == 0 && mode & 0o002 == 0)
}

pub open spec fn writer_translator_base_rule(mode: TranslatorMode, first: u64, base: u64, allowed: bool) -> bool {
    !allowed <==> (mode == TranslatorMode::PreservesArgv0 && base <= first)
}

pub open spec fn writer_cache_mapping_rule(identity: MapIdentity, perms: [u8; 4], path: &[u8], start: u64, base: u64, cache: bool) -> bool {
    cache <==> perms@[2] == b'x' && identity == (0u64, 0u64, 0u64) && path@.len() == 0 && base <= start
}

pub open spec fn writer_loader_address_rule(identity: MapIdentity, start: u64, requested_base: u64, eligible: bool) -> bool {
    eligible <==> start == requested_base && identity.2 > 0
}

pub open spec fn writer_argv_mode_rule(
    argv0: Option<&[u8]>, own: (&[u8], MapIdentity), first: (&[u8], MapIdentity), candidate: &[u8], mode: WriterArgvMode,
) -> bool {
    let explicit_translator = argv0 matches Some(argv) && exact_bytes_rule(argv@, candidate@, true);
    let original_program = argv0 matches Some(argv) && exact_bytes_rule(argv@, own.0@, true);
    let first_is_own = writer_image_matches_rule(own.0, own.1, first.0, first.1, true);
    &&& (mode is Prefixed) <==> explicit_translator
    &&& (mode is InspectOcf) <==> (!explicit_translator && original_program && first_is_own
        && !exact_bytes_rule(candidate@, own.0@, true))
}

pub open spec fn writer_split_path_rule(own: &[u8], first: &[u8], argv0: Option<&[u8]>, matched: bool) -> bool {
    matched <==> (argv0 matches Some(program) && exact_bytes_rule(own@, first@, true)
        && exact_bytes_rule(program@, first@, true))
}

}
