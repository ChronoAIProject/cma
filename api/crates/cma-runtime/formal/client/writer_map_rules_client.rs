use cma_runtime::enforcement::same_bytes;
use cma_runtime::writer_map_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_writer_writable(perms: [u8; 4]) {
    let write = writer_mapping_writable([b'r', b'w', b'x', b'p']);
    let read = writer_mapping_writable([b'r', b'-', b'x', b'p']);
    assert(write && !read); // checks writer_mapping_write_rule as writer-mapping-writable with writer_map_rules_client::check_writer_writable in writer_map_rules::writer_writable_contract
    let writable = writer_mapping_writable(perms);
    assert(writable ==> perms@[1] == b'w');
}

pub fn check_writer_executable(perms: [u8; 4]) {
    let exec = writer_mapping_executable([b'r', b'-', b'x', b'p']);
    let plain = writer_mapping_executable([b'r', b'-', b'-', b'p']);
    assert(exec && !plain); // checks writer_mapping_exec_rule as writer-mapping-executable with writer_map_rules_client::check_writer_executable in writer_map_rules::writer_executable_contract
    let executable = writer_mapping_executable(perms);
    assert(executable ==> perms@[2] == b'x');
}

pub fn check_writer_file(id: MapIdentity) {
    let file = writer_mapping_file((0, 0, 17));
    let anonymous = writer_mapping_file((1, 2, 0));
    assert(file && !anonymous); // checks writer_mapping_file_rule as writer-mapping-file with writer_map_rules_client::check_writer_file in writer_map_rules::writer_file_contract
    let backed = writer_mapping_file(id);
    assert(backed ==> id.2 > 0);
}

pub fn check_writer_unbacked(id: MapIdentity) {
    let anonymous = writer_mapping_unbacked((0, 0, 0));
    let backing_device = writer_mapping_unbacked((0, 1, 0));
    assert(anonymous && !backing_device); // checks writer_mapping_unbacked_rule as writer-mapping-unbacked with writer_map_rules_client::check_writer_unbacked in writer_map_rules::writer_unbacked_contract
    let unbacked = writer_mapping_unbacked(id);
    assert(unbacked ==> id == (0u64, 0u64, 0u64));
}

pub fn check_writer_path(path: &[u8]) {
    let absolute: &[u8] = b"/a";
    let empty: &[u8] = b"";
    proof { reveal_byteslit(b"/a"); }
    let actual = writer_clean_path(absolute);
    let missing = writer_clean_path(empty);
    assert(actual && !missing); // checks writer_clean_path_rule as writer-clean-path with writer_map_rules_client::check_writer_path in writer_map_rules::writer_path_contract
    let clean = writer_clean_path(path);
    assert(clean ==> path@.len() > 0 && path@[0] == b'/');
}

pub fn check_writer_read_only(id: MapIdentity, perms: [u8; 4], path: &[u8]) {
    let absolute: &[u8] = b"/a";
    proof { reveal_byteslit(b"/a"); }
    let original = writer_read_only_mapping((1, 2, 17), [b'r', b'-', b'x', b'p'], absolute);
    let writable = writer_read_only_mapping((1, 2, 17), [b'r', b'w', b'x', b'p'], absolute);
    assert(original && !writable); // checks writer_read_only_mapping_rule as writer-read-only with writer_map_rules_client::check_writer_read_only in writer_map_rules::writer_read_only_contract
    let accepted = writer_read_only_mapping(id, perms, path);
    assert(accepted ==> id.2 != 0 && perms@[1] != b'w');
}

pub fn check_writer_anonymous(id: MapIdentity, path: &[u8]) {
    let unnamed = writer_mapping_anonymous((0, 0, 0), b"");
    let named = writer_mapping_anonymous((0, 0, 0), b"[heap]");
    assert(unnamed && !named); // checks writer_mapping_anonymous_rule as writer-mapping-anonymous with writer_map_rules_client::check_writer_anonymous in writer_map_rules::writer_anonymous_contract
    let anonymous = writer_mapping_anonymous(id, path);
    assert(anonymous ==> path@.len() == 0 && id.2 == 0);
}

pub fn check_writer_kernel(id: MapIdentity, path: &[u8]) {
    let native: &[u8] = b"[vdso]";
    let syscalls: &[u8] = b"[vsyscall]";
    let unrelated: &[u8] = b"[stack]";
    proof {
        assert forall|i: int| 0 <= i < native@.len()
            implies #[trigger] native@[i] == native@[i] by {}
        assert forall|i: int| 0 <= i < syscalls@.len()
            implies #[trigger] syscalls@[i] == syscalls@[i] by {}
        assert(native@ == b"[vdso]"@ && syscalls@ == b"[vsyscall]"@);
        assert(same_bytes(native@, native@) && same_bytes(syscalls@, syscalls@));
        assert(unrelated@.len() != native@.len() && unrelated@.len() != syscalls@.len());
    }
    let vdso = writer_kernel_mapping((0, 0, 0), native);
    let vsyscall = writer_kernel_mapping((0, 0, 0), syscalls);
    let heap = writer_kernel_mapping((0, 0, 0), unrelated);
    assert(vdso && vsyscall && !heap); // checks writer_kernel_mapping_rule as writer-kernel-mapping with writer_map_rules_client::check_writer_kernel in writer_map_rules::writer_kernel_contract
    let kernel = writer_kernel_mapping(id, path);
    assert(kernel ==> id == (0u64, 0u64, 0u64));
}

pub fn check_writer_image(expected: MapIdentity, actual: MapIdentity, path: &[u8], mapped: &[u8]) {
    let original: &[u8] = b"/a";
    let other: &[u8] = b"/another";
    proof {
        assert(same_bytes(original@, original@));
        assert(original@.len() != other@.len());
    }
    let same = writer_image_matches(original, (1, 2, 17), original, (1, 2, 17));
    let displaced = writer_image_matches(original, (1, 2, 17), original, (1, 2, 18));
    let other_path = writer_image_matches(original, (1, 2, 17), other, (1, 2, 17));
    assert(same && !displaced && !other_path); // checks writer_image_matches_rule as writer-image-matches with writer_map_rules_client::check_writer_image in writer_map_rules::writer_image_contract
    let matched = writer_image_matches(path, expected, mapped, actual);
    assert(matched ==> expected == actual && path@.len() == mapped@.len());
}

pub fn check_writer_mode(uid: u32, mode: u32) {
    proof {
        assert(0o755u32 & 0o020 == 0 && 0o755u32 & 0o002 == 0) by (bit_vector);
        assert(0o775u32 & 0o020 != 0 && 0o757u32 & 0o002 != 0) by (bit_vector);
    }
    let root = writer_root_read_only(0, 0o755);
    let group = writer_root_read_only(0, 0o775);
    let world = writer_root_read_only(0, 0o757);
    let normal_user = writer_root_read_only(1, 0o755);
    assert(root && !group && !world && !normal_user); // checks writer_file_mode_rule as writer-file-mode with writer_map_rules_client::check_writer_mode in writer_map_rules::writer_mode_contract
    let allowed = writer_root_read_only(uid, mode);
    assert(allowed ==> uid == 0 && mode & 0o020 == 0 && mode & 0o002 == 0);
}

pub fn check_writer_base(mode: TranslatorMode, first: u64, base: u64) {
    let shifted = writer_translator_base(TranslatorMode::PreservesArgv0, 17, 18);
    let equal = writer_translator_base(TranslatorMode::PreservesArgv0, 17, 17);
    let prefixed = writer_translator_base(TranslatorMode::Prefixed, 17, 16);
    assert(shifted && !equal && prefixed); // checks writer_translator_base_rule as writer-translator-base with writer_map_rules_client::check_writer_base in writer_map_rules::writer_base_contract
    let allowed = writer_translator_base(mode, first, base);
    assert(allowed && mode == TranslatorMode::PreservesArgv0 ==> base > first);
}

pub fn check_writer_cache(id: MapIdentity, perms: [u8; 4], path: &[u8], start: u64, base: u64) {
    let exact = writer_cache_mapping((0, 0, 0), [b'r', b'-', b'x', b'p'], b"", 17, 17);
    let earlier = writer_cache_mapping((0, 0, 0), [b'r', b'-', b'x', b'p'], b"", 16, 17);
    let named = writer_cache_mapping((0, 0, 0), [b'r', b'-', b'x', b'p'], b"[heap]", 17, 17);
    assert(exact && !earlier && !named); // checks writer_cache_mapping_rule as writer-cache-mapping with writer_map_rules_client::check_writer_cache in writer_map_rules::writer_cache_contract
    let cache = writer_cache_mapping(id, perms, path, start, base);
    assert(cache ==> base <= start && path@.len() == 0 && perms@[2] == b'x');
}

pub fn check_writer_loader(id: MapIdentity, start: u64, base: u64) {
    let exact = writer_loader_address((1, 2, 17), 20, 20);
    let unrelated = writer_loader_address((1, 2, 17), 21, 20);
    let unbacked = writer_loader_address((0, 0, 0), 20, 20);
    assert(exact && !unrelated && !unbacked); // checks writer_loader_address_rule as writer-loader-address with writer_map_rules_client::check_writer_loader in writer_map_rules::writer_loader_contract
    let eligible = writer_loader_address(id, start, base);
    assert(eligible ==> start == base && id.2 > 0);
}

pub fn check_writer_argv(argv0: Option<&[u8]>, own: (&[u8], MapIdentity), first: (&[u8], MapIdentity), candidate: &[u8]) {
    let original = (b"/program".as_slice(), (1u64, 2u64, 17u64));
    let prefixed = writer_argv_mode(Some(b"/translator"), original, original, b"/translator");
    let original_argv = writer_argv_mode(Some(b"/program"), original, original, b"/translator");
    let foreign = writer_argv_mode(Some(b"/program"), original, (b"/program", (1, 2, 18)), b"/translator");
    assert(prefixed is Prefixed && original_argv is InspectOcf && foreign is Refuse); // checks writer_argv_mode_rule as writer-argv-mode with writer_map_rules_client::check_writer_argv in writer_map_rules::writer_argv_contract
    let mode = writer_argv_mode(argv0, own, first, candidate);
    assert(mode is InspectOcf ==> own.1 == first.1 && argv0 is Some);
}

pub fn check_writer_split(own: &[u8], first: &[u8], argv0: Option<&[u8]>) {
    let exact = writer_split_paths(b"/program", b"/program", Some(b"/program"));
    let other = writer_split_paths(b"/program", b"/launcher", Some(b"/program"));
    let absent = writer_split_paths(b"/program", b"/program", None);
    assert(exact && !other && !absent); // checks writer_split_path_rule as writer-split-paths with writer_map_rules_client::check_writer_split in writer_map_rules::writer_split_contract
    let matched = writer_split_paths(own, first, argv0);
    assert(matched ==> argv0 is Some && own@.len() == first@.len());
}

}
