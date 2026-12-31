use cma_runtime::enforcement::matches_at;
use cma_runtime::writer_map_parser::*;

use vstd::prelude::*;

verus! {

pub fn check_line() {
    proof {
        reveal_byteslit(b"1-2");
        reveal_byteslit(b" 1-2");
        reveal_byteslit(b"1\0-2");
        reveal_byteslit(b"1\r-2");
    }
    let valid = writer_mapping_line(b"1-2");
    let leading_space = writer_mapping_line(b" 1-2");
    let nul = writer_mapping_line(b"1\0-2");
    let cr = writer_mapping_line(b"1\r-2");
    assert(valid && !leading_space && !nul && !cr); // checks writer_mapping_line_rule as parser-line with writer_map_parser_client::check_line in writer_map_parser::writer_mapping_line_contract
}

pub fn check_range() {
    let rising = writer_mapping_range(12, 13);
    let equal = writer_mapping_range(12, 12);
    let inverted = writer_mapping_range(13, 12);
    assert(rising && !equal && !inverted); // checks writer_mapping_range_rule as parser-range with writer_map_parser_client::check_range in writer_map_parser::writer_mapping_range_contract
}

pub fn check_perms() {
    let valid = writer_mapping_perms([b'r', b'-', b'x', b'p']);
    let invalid_kind = writer_mapping_perms([b'r', b'-', b'x', b'-']);
    let invalid_byte = writer_mapping_perms([b'w', b'-', b'x', b'p']);
    assert(valid && !invalid_kind && !invalid_byte); // checks writer_mapping_perms_rule as parser-perms with writer_map_parser_client::check_perms in writer_map_parser::writer_mapping_perms_contract
}

pub fn check_backing() {
    let anonymous = writer_backing_name(0, b"");
    let named = writer_backing_name(7, b"/file");
    let empty_file = writer_backing_name(7, b"");
    assert(anonymous && named && !empty_file); // checks writer_backing_name_rule as parser-backing with writer_map_parser_client::check_backing in writer_map_parser::writer_backing_name_contract
}

pub fn check_content() {
    proof {
        reveal_byteslit(b"x y");
        reveal_byteslit(b"  x y");
        reveal_byteslit(b"   ");
    }
    let start = writer_mapping_content(b"x y");
    let leading = writer_mapping_content(b"  x y");
    let blank = writer_mapping_content(b"   ");
    assert(start == 0 && leading == 2 && blank == 3); // checks writer_mapping_content_rule as parser-content with writer_map_parser_client::check_content in writer_map_parser::writer_mapping_content_contract
}

pub fn check_field() {
    proof {
        reveal_byteslit(b"  x y");
        reveal_byteslit(b"xx");
        reveal_byteslit(b" ");
    }
    let first = writer_mapping_field(b"  x y");
    let only = writer_mapping_field(b"xx");
    let missing = writer_mapping_field(b" ");
    assert(first == Some((2usize, 3usize)) && only == Some((0usize, 2usize)) && missing.is_none()); // checks writer_mapping_field_rule as parser-field with writer_map_parser_client::check_field in writer_map_parser::writer_mapping_field_contract
}

pub fn check_body() {
    proof {
        reveal_byteslit(b"x\n");
        reveal_byteslit(b"x\n\n");
        reveal_byteslit(b"x");
    }
    let one = writer_mapping_body(b"x\n");
    let two = writer_mapping_body(b"x\n\n");
    let no_end = writer_mapping_body(b"x");
    let empty = writer_mapping_body(b"");
    assert(one == 1 && two == 2 && no_end == 1 && empty == 0); // checks writer_mapping_body_rule as parser-body with writer_map_parser_client::check_body in writer_map_parser::writer_mapping_body_contract
}

pub fn check_aux_layout() {
    let complete = writer_aux_layout(32, 16);
    let empty = writer_aux_layout(0, 16);
    let incomplete = writer_aux_layout(17, 16);
    assert(complete && !empty && !incomplete); // checks writer_aux_layout_rule as parser-aux-layout with writer_map_parser_client::check_aux_layout in writer_map_parser::writer_aux_layout_contract
}

pub fn check_aux_terminator() {
    proof {
        reveal_byteslit(b"\0\0");
        reveal_byteslit(b"\0a");
    }
    let terminator = writer_aux_terminator(b"\0\0");
    let partial = writer_aux_terminator(b"\0a");
    assert(terminator && !partial); // checks writer_aux_terminator_rule as parser-aux-terminator with writer_map_parser_client::check_aux_terminator in writer_map_parser::writer_aux_terminator_contract
}

pub fn check_aux_entry() {
    let terminal = writer_aux_entry(0, None);
    let first = writer_aux_entry(7, None);
    let repeated_zero = writer_aux_entry(7, Some(0));
    let other = writer_aux_entry(8, None);
    assert(terminal == WriterAuxEntry::Refuse && first == WriterAuxEntry::ReadLoader && repeated_zero == WriterAuxEntry::Refuse && other == WriterAuxEntry::Keep); // checks writer_aux_entry_rule as parser-aux-entry with writer_map_parser_client::check_aux_entry in writer_map_parser::writer_aux_entry_contract
}

pub fn check_aux_loader() {
    let present = writer_aux_loader(Some(17));
    let zero = writer_aux_loader(Some(0));
    let absent = writer_aux_loader(None);
    assert(present == Some(17) && zero.is_none() && absent.is_none()); // checks writer_aux_loader_rule as parser-aux-loader with writer_map_parser_client::check_aux_loader in writer_map_parser::writer_aux_loader_contract
}

pub fn check_device() {
    proof {
        assert((0x0801u64 & 0xfff00) >> 8 == 8 && 0x0801u64 & 0xff == 1) by (bit_vector);
        assert((0x0010_0000_0000_0123u64 & 0xfff00) >> 8 == 1
            && 0x0010_0000_0000_0123u64 >> 20 == 0x100_0000_00) by (bit_vector);
    }
    let plain = writer_device_projection(0x0801);
    let large = writer_device_projection(0x0010_0000_0000_0123);
    assert(plain.0 & 0xfff == 8 && plain.1 & 0xff == 1 && large.0 & 0xfff == 1 && large.1 >> 8 == 0x100_0000_00); // checks writer_device_projection_rule as parser-device with writer_map_parser_client::check_device in writer_map_parser::writer_device_projection_contract
}

pub fn check_digit() {
    let decimal = writer_digit(b'9', false);
    let base16 = writer_digit(b'a', true);
    let bad_hex = writer_digit(b'g', true);
    let bad_decimal = writer_digit(b'a', false);
    assert(decimal == Some(9) && base16 == Some(10) && bad_hex.is_none() && bad_decimal.is_none()); // checks writer_digit_rule as parser-digit with writer_map_parser_client::check_digit in writer_map_parser::writer_digit_contract
}

pub fn check_number() {
    proof {
        reveal_byteslit(b"00");
        reveal_byteslit(b"f");
    }
    let zeroes: &[u8] = b"00";
    let digit: &[u8] = b"f";
    proof {
        assert forall|at: int| 0 <= at < zeroes@.len()
            implies writer_digit_value(#[trigger] zeroes@[at], false) is Some by {
            assert(at == 0 || at == 1);
        }
        assert forall|at: int| 0 <= at < digit@.len()
            implies writer_digit_value(#[trigger] digit@[at], true) is Some by {
            assert(at == 0);
        }
        assert(!(writer_digit_value(digit@[0], false) is Some));
        reveal_with_fuel(writer_number_value, 3);
        assert(zeroes@.drop_last().len() == 1);
        assert(zeroes@.drop_last().drop_last().len() == 0);
        assert(digit@.drop_last().len() == 0);
        assert(zeroes@.last() == b'0' && zeroes@.drop_last().last() == b'0' && digit@.last() == b'f');
        assert(writer_number_value(zeroes@, false) == 0 && writer_number_value(digit@, true) == 15);
    }
    let zero = writer_number(zeroes, false);
    let hex = writer_number(digit, true);
    let bad = writer_number(digit, false);
    let empty = writer_number(b"", true);
    assert(zero == Some(0) && hex == Some(15) && bad.is_none() && empty.is_none()); // checks writer_number_rule as parser-number with writer_map_parser_client::check_number in writer_map_parser::writer_number_contract
}

pub fn check_last_component() {
    proof {
        reveal_byteslit(b"/a/b");
        reveal_byteslit(b"a");
        reveal_byteslit(b"/");
    }
    let parent = writer_last_component(b"/a/b");
    let no_slash = writer_last_component(b"a");
    let empty_tail = writer_last_component(b"/");
    assert(parent == 3 && no_slash == 0 && empty_tail == 1); // checks writer_component_rule as parser-last-component with writer_map_parser_client::check_last_component in writer_map_parser::writer_last_component_contract
}

pub fn check_library_path() {
    let valid: &[u8] = b"/lib/a.so";
    let refused: &[u8] = b"a.so";
    proof {
        reveal_byteslit(b"/lib/a.so");
        reveal_byteslit(b"/lib/");
        reveal_byteslit(b"/../");
        reveal_byteslit(b"/./");
        reveal_byteslit(b".so");
        let ghost raw = valid@;
        assert(matches_at(raw, b"/lib/"@, 0)) by {
            assert forall|j: int| 0 <= j < 5 implies #[trigger] raw[j] == b"/lib/"@[j] by {
                assert(j == 0 || j == 1 || j == 2 || j == 3 || j == 4);
            }
        }
        assert forall|j: int| 0 <= j < raw.len() implies #[trigger] raw[j] != b'.' || j == 6 by {
            assert(0 <= j <= 8);
        }
        assert forall|at: int| #[trigger] matches_at(raw, b"/../"@, at) implies false by {
            assert(raw[at + 1] == b'.');
            assert(at + 1 == 6);
            assert(at == 5);
            assert(raw[at + 0] == b'/');
        }
        assert forall|at: int| #[trigger] matches_at(raw, b"/./"@, at) implies false by {
            assert(raw[at + 1] == b'.');
            assert(at + 1 == 6);
            assert(at == 5);
            assert(raw[at + 0] == b'/');
        }
        assert(writer_component_rule(valid, 5)) by {
            assert forall|j: int| 5 <= j < raw.len() implies #[trigger] raw[j] != b'/' by {
                assert(5 <= j <= 8);
            }
        }
        assert(matches_at(raw.skip(5), b".so"@, 1)) by {
            assert forall|j: int| 0 <= j < 3
                implies #[trigger] raw.skip(5)[1 + j] == b".so"@[j] by {
                assert(j == 0 || j == 1 || j == 2);
            }
        }
    }
    let shared = writer_library_path(valid);
    let relative = writer_library_path(refused);
    assert(shared && !relative); // checks writer_library_path_rule as parser-library-path with writer_map_parser_client::check_library_path in writer_map_parser::writer_library_path_contract
}

}
