use cma_runtime::writer_map_rules::*;

const RX: [u8; 4] = *b"r-xp";
const RWX: [u8; 4] = *b"rwxp";
const UNBACKED: MapIdentity = (0, 0, 0);
const FILE: MapIdentity = (1, 2, 17);

#[test]
fn writer_writable_contract() {
    assert!(writer_mapping_writable(RWX));
    assert!(!writer_mapping_writable(RX));
    assert!(!writer_mapping_writable(*b"w--p"));
}

#[test]
fn writer_executable_contract() {
    assert!(writer_mapping_executable(RX));
    assert!(!writer_mapping_executable(*b"r--p"));
    assert!(!writer_mapping_executable(*b"x--p"));
}

#[test]
fn writer_file_contract() {
    assert!(writer_mapping_file((0, 0, 17)));
    assert!(!writer_mapping_file((1, 2, 0)));
}

#[test]
fn writer_unbacked_contract() {
    assert!(writer_mapping_unbacked(UNBACKED));
    for identity in [(1, 0, 0), (0, 1, 0), (0, 0, 1)] {
        assert!(!writer_mapping_unbacked(identity));
    }
}

#[test]
fn writer_path_contract() {
    assert!(writer_clean_path(b"/a"));
    assert!(writer_clean_path(b"/a (deleted) extra"));
    for name in [b"".as_slice(), b"relative", b"/a (deleted)", b"/memfd:a"] {
        assert!(!writer_clean_path(name));
    }
}

#[test]
fn writer_read_only_contract() {
    assert!(writer_read_only_mapping(FILE, RX, b"/a"));
    assert!(!writer_read_only_mapping(FILE, RWX, b"/a"));
    assert!(!writer_read_only_mapping(UNBACKED, RX, b"/a"));
    assert!(!writer_read_only_mapping(FILE, RX, b"/a (deleted)"));
}

#[test]
fn writer_anonymous_contract() {
    assert!(writer_mapping_anonymous(UNBACKED, b""));
    assert!(!writer_mapping_anonymous(UNBACKED, b"[heap]"));
    assert!(!writer_mapping_anonymous(FILE, b""));
}

#[test]
fn writer_kernel_contract() {
    assert!(writer_kernel_mapping(UNBACKED, b"[vdso]"));
    assert!(writer_kernel_mapping(UNBACKED, b"[vsyscall]"));
    assert!(!writer_kernel_mapping(UNBACKED, b"[heap]"));
    assert!(!writer_kernel_mapping(FILE, b"[vdso]"));
}

#[test]
fn writer_image_contract() {
    assert!(writer_image_matches(b"/a", FILE, b"/a", FILE));
    assert!(!writer_image_matches(b"/a", FILE, b"/b", FILE));
    for identity in [(0, 2, 17), (1, 0, 17), (1, 2, 18)] {
        assert!(!writer_image_matches(b"/a", FILE, b"/a", identity));
    }
}

#[test]
fn writer_mode_contract() {
    assert!(writer_root_read_only(0, 0o755));
    assert!(!writer_root_read_only(0, 0o775));
    assert!(!writer_root_read_only(0, 0o757));
    assert!(!writer_root_read_only(1, 0o755));
}

#[test]
fn writer_base_contract() {
    assert!(writer_translator_base(TranslatorMode::PreservesArgv0, 17, 18));
    assert!(!writer_translator_base(TranslatorMode::PreservesArgv0, 17, 17));
    assert!(!writer_translator_base(TranslatorMode::PreservesArgv0, 17, 16));
    assert!(writer_translator_base(TranslatorMode::Prefixed, 17, 16));
}

#[test]
fn writer_cache_contract() {
    assert!(writer_cache_mapping(UNBACKED, RX, b"", 17, 17));
    assert!(writer_cache_mapping(UNBACKED, RWX, b"", 18, 17));
    assert!(!writer_cache_mapping(UNBACKED, RX, b"", 16, 17));
    assert!(!writer_cache_mapping(UNBACKED, RX, b"[heap]", 17, 17));
    assert!(!writer_cache_mapping(FILE, RX, b"", 17, 17));
    assert!(!writer_cache_mapping(UNBACKED, *b"r--p", b"", 17, 17));
}

#[test]
fn writer_loader_contract() {
    assert!(writer_loader_address(FILE, 20, 20));
    assert!(!writer_loader_address(UNBACKED, 20, 20));
    assert!(!writer_loader_address(FILE, 21, 20));
}

#[test]
fn writer_argv_contract() {
    let own = (b"/program".as_slice(), FILE);
    assert_eq!(
        writer_argv_mode(Some(b"/translator"), own, own, b"/translator"),
        WriterArgvMode::Prefixed
    );
    assert_eq!(
        writer_argv_mode(Some(b"/program"), own, own, b"/translator"),
        WriterArgvMode::InspectOcf
    );
    assert_eq!(
        writer_argv_mode(
            Some(b"/program"),
            own,
            (b"/program", (1, 2, 18)),
            b"/translator"
        ),
        WriterArgvMode::Refuse
    );
    assert_eq!(
        writer_argv_mode(None, own, own, b"/translator"),
        WriterArgvMode::Refuse
    );
    assert_eq!(
        writer_argv_mode(Some(b"/program"), own, own, b"/program"),
        WriterArgvMode::Prefixed
    );
}

#[test]
fn writer_split_contract() {
    assert!(writer_split_paths(
        b"/program",
        b"/program",
        Some(b"/program")
    ));
    assert!(!writer_split_paths(
        b"/program",
        b"/launcher",
        Some(b"/program")
    ));
    assert!(!writer_split_paths(
        b"/program",
        b"/program",
        Some(b"/launcher")
    ));
    assert!(!writer_split_paths(b"/program", b"/program", None));
}
