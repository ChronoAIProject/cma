//! Linux mapping identity and the permissions used for writer exemptions.

use crate::enforcement::{bytes_at, exact_bytes};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Kernel device major number, device minor number and file inode.
pub type MapIdentity = (u64, u64, u64);

#[cfg_attr(verus_keep_ghost, verus_spec(writable => ensures writer_mapping_write_rule(perms, writable)))]
pub fn writer_mapping_writable(perms: [u8; 4]) -> bool {
    perms[1] == b'w'
}

#[cfg_attr(verus_keep_ghost, verus_spec(executable => ensures writer_mapping_exec_rule(perms, executable)))]
pub fn writer_mapping_executable(perms: [u8; 4]) -> bool {
    perms[2] == b'x'
}

#[cfg_attr(verus_keep_ghost, verus_spec(file => ensures writer_mapping_file_rule(identity, file)))]
pub fn writer_mapping_file(identity: MapIdentity) -> bool {
    identity.2 != 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(unbacked => ensures writer_mapping_unbacked_rule(identity, unbacked)))]
pub fn writer_mapping_unbacked(identity: MapIdentity) -> bool {
    identity.0 == 0 && identity.1 == 0 && identity.2 == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures writer_clean_path_rule(path, valid)))]
pub fn writer_clean_path(path: &[u8]) -> bool {
    if path.is_empty() || path[0] != b'/' || bytes_at(path, b"/memfd:", 0) {
        return false;
    }
    let suffix = b" (deleted)";
    path.len() < suffix.len() || !bytes_at(path, suffix, path.len() - suffix.len())
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures writer_read_only_mapping_rule(identity, perms, path, valid)))]
pub fn writer_read_only_mapping(identity: MapIdentity, perms: [u8; 4], path: &[u8]) -> bool {
    writer_mapping_file(identity) && !writer_mapping_writable(perms) && writer_clean_path(path)
}

#[cfg_attr(verus_keep_ghost, verus_spec(anonymous => ensures writer_mapping_anonymous_rule(identity, path, anonymous)))]
pub fn writer_mapping_anonymous(identity: MapIdentity, path: &[u8]) -> bool {
    writer_mapping_unbacked(identity) && path.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_spec(kernel => ensures writer_kernel_mapping_rule(identity, path, kernel)))]
pub fn writer_kernel_mapping(identity: MapIdentity, path: &[u8]) -> bool {
    writer_mapping_unbacked(identity)
        && (exact_bytes(path, b"[vdso]") || exact_bytes(path, b"[vsyscall]"))
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures writer_image_matches_rule(path, identity, mapped_path, mapped_identity, matched)))]
pub fn writer_image_matches(
    path: &[u8],
    identity: MapIdentity,
    mapped_path: &[u8],
    mapped_identity: MapIdentity,
) -> bool {
    exact_bytes(path, mapped_path)
        && identity.0 == mapped_identity.0
        && identity.1 == mapped_identity.1
        && identity.2 == mapped_identity.2
}

/// POSIX sys/stat.h defines S_IWGRP as 0020 and S_IWOTH as 0002.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures writer_file_mode_rule(uid, mode, allowed)))]
pub fn writer_root_read_only(uid: u32, mode: u32) -> bool {
    let allowed = uid == 0 && mode & 0o022 == 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert((mode & 0o022 == 0) == (mode & 0o020 == 0 && mode & 0o002 == 0)) by (bit_vector);
    }
    allowed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranslatorMode {
    Prefixed,
    PreservesArgv0,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures writer_translator_base_rule(mode, first, base, allowed)))]
pub fn writer_translator_base(mode: TranslatorMode, first: u64, base: u64) -> bool {
    match mode {
        TranslatorMode::Prefixed => true,
        TranslatorMode::PreservesArgv0 => base > first,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(cache => ensures writer_cache_mapping_rule(identity, perms, path, start, base, cache)))]
pub fn writer_cache_mapping(
    identity: MapIdentity,
    perms: [u8; 4],
    path: &[u8],
    start: u64,
    base: u64,
) -> bool {
    writer_mapping_executable(perms) && writer_mapping_anonymous(identity, path) && start >= base
}

#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures writer_loader_address_rule(identity, start, requested_base, eligible)))]
pub fn writer_loader_address(identity: MapIdentity, start: u64, requested_base: u64) -> bool {
    start == requested_base && writer_mapping_file(identity)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WriterArgvMode {
    Prefixed,
    InspectOcf,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(mode => ensures writer_argv_mode_rule(argv0, own, first, candidate, mode)))]
pub fn writer_argv_mode(
    argv0: Option<&[u8]>,
    own: (&[u8], MapIdentity),
    first: (&[u8], MapIdentity),
    candidate: &[u8],
) -> WriterArgvMode {
    let Some(argv0) = argv0 else {
        return WriterArgvMode::Refuse;
    };
    if exact_bytes(argv0, candidate) {
        return WriterArgvMode::Prefixed;
    }
    if exact_bytes(argv0, own.0)
        && writer_image_matches(own.0, own.1, first.0, first.1)
        && !exact_bytes(candidate, own.0)
    {
        return WriterArgvMode::InspectOcf;
    }
    WriterArgvMode::Refuse
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures writer_split_path_rule(own, first, argv0, matched)))]
pub fn writer_split_paths(own: &[u8], first: &[u8], argv0: Option<&[u8]>) -> bool {
    exact_bytes(own, first)
        && match argv0 {
            Some(executable) => exact_bytes(executable, first),
            None => false,
        }
}
