use cma_runtime::writer_map_parser::*;

#[test]
fn writer_mapping_line_contract() {
    let valid = writer_mapping_line(b"1-2");
    let leading_space = writer_mapping_line(b" 1-2");
    let nul = writer_mapping_line(b"1\0-2");
    let cr = writer_mapping_line(b"1\r-2");
    assert!(valid && !leading_space && !nul && !cr);
}

#[test]
fn writer_mapping_range_contract() {
    let rising = writer_mapping_range(12, 13);
    let equal = writer_mapping_range(12, 12);
    let inverted = writer_mapping_range(13, 12);
    assert!(rising && !equal && !inverted);
}

#[test]
fn writer_mapping_perms_contract() {
    let valid = writer_mapping_perms([b'r', b'-', b'x', b'p']);
    let invalid_kind = writer_mapping_perms([b'r', b'-', b'x', b'-']);
    let invalid_byte = writer_mapping_perms([b'w', b'-', b'x', b'p']);
    assert!(valid && !invalid_kind && !invalid_byte);
}

#[test]
fn writer_backing_name_contract() {
    let anonymous = writer_backing_name(0, b"");
    let named = writer_backing_name(7, b"/file");
    let empty_file = writer_backing_name(7, b"");
    assert!(anonymous && named && !empty_file);
}

#[test]
fn writer_mapping_content_contract() {
    let start = writer_mapping_content(b"x y");
    let leading = writer_mapping_content(b"  x y");
    let blank = writer_mapping_content(b"   ");
    assert!(start == 0 && leading == 2 && blank == 3);
}

#[test]
fn writer_mapping_field_contract() {
    let first = writer_mapping_field(b"  x y");
    let only = writer_mapping_field(b"xx");
    let missing = writer_mapping_field(b" ");
    assert!(first == Some((2usize, 3usize)) && only == Some((0usize, 2usize)) && missing.is_none());
}

#[test]
fn writer_mapping_body_contract() {
    let one = writer_mapping_body(b"x\n");
    let two = writer_mapping_body(b"x\n\n");
    let no_end = writer_mapping_body(b"x");
    let empty = writer_mapping_body(b"");
    assert!(one == 1 && two == 2 && no_end == 1 && empty == 0);
}

#[test]
fn writer_aux_layout_contract() {
    let complete = writer_aux_layout(32, 16);
    let empty = writer_aux_layout(0, 16);
    let incomplete = writer_aux_layout(17, 16);
    assert!(complete && !empty && !incomplete);
}

#[test]
fn writer_aux_terminator_contract() {
    let terminator = writer_aux_terminator(b"\0\0");
    let partial = writer_aux_terminator(b"\0a");
    assert!(terminator && !partial);
}

#[test]
fn writer_aux_entry_contract() {
    let terminal = writer_aux_entry(0, None);
    let first = writer_aux_entry(7, None);
    let repeated_zero = writer_aux_entry(7, Some(0));
    let other = writer_aux_entry(8, None);
    assert!(terminal == WriterAuxEntry::Refuse && first == WriterAuxEntry::ReadLoader && repeated_zero == WriterAuxEntry::Refuse && other == WriterAuxEntry::Keep);
}

#[test]
fn writer_aux_loader_contract() {
    let present = writer_aux_loader(Some(17));
    let zero = writer_aux_loader(Some(0));
    let absent = writer_aux_loader(None);
    assert!(present == Some(17) && zero.is_none() && absent.is_none());
}

#[test]
fn writer_device_projection_contract() {
    let plain = writer_device_projection(0x0801);
    let large = writer_device_projection(0x0010_0000_0000_0123);
    assert!(plain == (8u64, 1u64) && large == (0x10_0001u64, 0x100_0000_0023u64));
}

#[test]
fn writer_digit_contract() {
    let decimal = writer_digit(b'9', false);
    let base16 = writer_digit(b'a', true);
    let bad_hex = writer_digit(b'g', true);
    let bad_decimal = writer_digit(b'a', false);
    assert!(decimal == Some(9) && base16 == Some(10) && bad_hex.is_none() && bad_decimal.is_none());
}

#[test]
fn writer_number_contract() {
    let zero = writer_number(b"00", false);
    let hex = writer_number(b"f", true);
    let bad = writer_number(b"f", false);
    let empty = writer_number(b"", true);
    assert!(zero == Some(0) && hex == Some(15) && bad.is_none() && empty.is_none());
}

#[test]
fn writer_last_component_contract() {
    let parent = writer_last_component(b"/a/b");
    let no_slash = writer_last_component(b"a");
    let empty_tail = writer_last_component(b"/");
    assert!(parent == 3 && no_slash == 0 && empty_tail == 1);
}

#[test]
fn writer_library_path_contract() {
    let shared = writer_library_path(b"/lib/a.so");
    let versioned = writer_library_path(b"/usr/lib/a.so.1");
    let parent = writer_library_path(b"/lib/../a.so");
    let directory = writer_library_path(b"/lib/a.so/x");
    assert!(shared && versioned && !parent && !directory);
}
