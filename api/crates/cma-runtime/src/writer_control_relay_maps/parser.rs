//! Native mapping records and auxiliary vector fields used for writer checks.

use crate::enforcement::{bytes_at, response_contains};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("parser_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures writer_mapping_line_rule(line, valid)))]
pub fn writer_mapping_line(line: &[u8]) -> bool {
    if line.is_empty() || line[0] == b' ' {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= line@.len(), line@.len() > 0, line@[0] != b' ',
            forall|i: int| 0 <= i < index ==> #[trigger] line@[i] != b'\r' && line@[i] != 0,
        decreases line@.len() - index
    ))]
    while index < line.len() {
        let byte = line[index];
        if byte == b'\r' || byte == 0 {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures writer_mapping_range_rule(start, end, valid)))]
pub fn writer_mapping_range(start: u64, end: u64) -> bool {
    start < end
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures writer_mapping_perms_rule(permissions, valid)))]
pub fn writer_mapping_perms(permissions: [u8; 4]) -> bool {
    matches!(permissions[0], b'r' | b'-')
        && matches!(permissions[1], b'w' | b'-')
        && matches!(permissions[2], b'x' | b'-')
        && matches!(permissions[3], b'p' | b's')
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures writer_backing_name_rule(inode, path, valid)))]
pub fn writer_backing_name(inode: u64, path: &[u8]) -> bool {
    inode == 0 || !path.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_spec(offset => ensures writer_mapping_content_rule(line, offset)))]
pub fn writer_mapping_content(line: &[u8]) -> usize {
    let mut offset = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            offset <= line@.len(),
            forall|at: int| 0 <= at < offset ==> #[trigger] line@[at] == b' ',
        decreases line@.len() - offset
    ))]
    while offset < line.len() {
        if line[offset] != b' ' {
            return offset;
        }
        offset += 1;
    }
    offset
}

#[cfg_attr(verus_keep_ghost, verus_spec(field => ensures writer_mapping_field_rule(line, field)))]
pub fn writer_mapping_field(line: &[u8]) -> Option<(usize, usize)> {
    let start = writer_mapping_content(line);
    if start == line.len() {
        return None;
    }
    let mut end = start + 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            writer_mapping_content_rule(line, start), start < end <= line@.len(),
            forall|at: int| start <= at < end ==> #[trigger] line@[at] != b' ',
        decreases line@.len() - end
    ))]
    while end < line.len() {
        if line[end] == b' ' {
            return Some((start, end));
        }
        end += 1;
    }
    Some((start, end))
}

#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures writer_mapping_body_rule(maps, end)))]
pub fn writer_mapping_body(maps: &[u8]) -> usize {
    let len = maps.len();
    if len > 0 && maps[len - 1] == b'\n' {
        len - 1
    } else {
        len
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures writer_aux_layout_rule(bytes, pair, valid)))]
pub fn writer_aux_layout(bytes: usize, pair: usize) -> bool {
    pair != 0 && bytes >= pair && bytes % pair == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(terminal => ensures writer_aux_terminator_rule(pair, terminal)))]
pub fn writer_aux_terminator(pair: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= pair@.len(),
            forall|at: int| 0 <= at < index ==> #[trigger] pair@[at] == 0,
        decreases pair@.len() - index
    ))]
    while index < pair.len() {
        if pair[index] != 0 {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WriterAuxEntry {
    Refuse,
    Keep,
    ReadLoader,
}

// Linux getauxval(3) and elf.h define AT_NULL and AT_BASE.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures writer_aux_entry_rule(key, previous, action)))]
pub fn writer_aux_entry(key: usize, previous: Option<u64>) -> WriterAuxEntry {
    match key {
        0 => WriterAuxEntry::Refuse,
        7 if previous.is_none() => WriterAuxEntry::ReadLoader,
        7 => WriterAuxEntry::Refuse,
        _ => WriterAuxEntry::Keep,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(base => ensures writer_aux_loader_rule(previous, base)))]
pub fn writer_aux_loader(previous: Option<u64>) -> Option<u64> {
    match previous {
        Some(0) => None,
        base => base,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(device => ensures writer_device_projection_rule(raw, device)))]
pub fn writer_device_projection(raw: u64) -> (u64, u64) {
    let major = ((raw >> 8) & 0xfff) | ((raw >> 32) & !0xfff);
    let minor = (raw & 0xff) | ((raw >> 12) & !0xff);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(
            (((raw >> 8) & 0xfff) | ((raw >> 32) & !0xfff)) & 0xfff == (raw & 0xfff00) >> 8
            && (((raw >> 8) & 0xfff) | ((raw >> 32) & !0xfff)) >> 12 == raw >> 44
            && ((raw & 0xff) | ((raw >> 12) & !0xff)) & 0xff == raw & 0xff
            && ((raw & 0xff) | ((raw >> 12) & !0xff)) >> 8 == raw >> 20
        ) by (bit_vector);
    }
    (major, minor)
}

#[cfg_attr(verus_keep_ghost, verus_spec(digit => ensures writer_digit_rule(byte, hex, digit)))]
pub fn writer_digit(byte: u8, hex: bool) -> Option<u8> {
    if byte.is_ascii_digit() {
        Some(byte - b'0')
    } else if hex && matches!(byte, b'a'..=b'f') {
        Some(byte - b'a' + 10)
    } else if hex && matches!(byte, b'A'..=b'F') {
        Some(byte - b'A' + 10)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures writer_number_rule(bytes, hex, value)))]
pub fn writer_number(bytes: &[u8], hex: bool) -> Option<u64> {
    if bytes.is_empty() {
        return None;
    }
    let base = if hex { 16 } else { 10 };
    let mut value = 0u64;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes@.len() > 0, index <= bytes@.len(),
            base == writer_base(hex),
            value as int == writer_number_value(bytes@.take(index as int), hex),
            forall|at: int| 0 <= at < index ==> writer_digit_value(#[trigger] bytes@[at], hex) is Some,
        decreases bytes@.len() - index
    ))]
    while index < bytes.len() {
        let digit = writer_digit(bytes[index], hex)?;
        let next = u128::from(value) * base + u128::from(digit);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let ghost prefix = bytes@.take(index as int + 1);
            assert(prefix.drop_last() =~= bytes@.take(index as int));
            assert(prefix.last() == bytes@[index as int]);
            reveal_with_fuel(writer_number_value, 2);
            assert(writer_number_value(prefix, hex) == next);
        }
        if next > u128::from(u64::MAX) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                if writer_numeric_bytes(bytes@, hex) {
                    writer_number_prefix_bound(bytes@, index as int + 1, hex);
                }
            }
            return None;
        }
        value = next as u64;
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(bytes@.take(index as int) =~= bytes@);
    }
    Some(value)
}

#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures writer_component_rule(path, limit)))]
pub fn writer_last_component(path: &[u8]) -> usize {
    let mut start = path.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start <= path@.len(),
            forall|at: int| start <= at < path@.len() ==> #[trigger] path@[at] != b'/',
        decreases start
    ))]
    while start > 0 {
        if path[start - 1] == b'/' {
            return start;
        }
        start -= 1;
    }
    start
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures writer_library_path_rule(path, allowed)))]
pub fn writer_library_path(path: &[u8]) -> bool {
    if !(bytes_at(path, b"/lib/", 0) || bytes_at(path, b"/usr/lib/", 0))
        || response_contains(path, b"/../")
        || response_contains(path, b"/./")
    {
        return false;
    }
    let start = writer_last_component(path);
    let name = &path[start..];
    if name.len() <= 3 {
        return false;
    }
    bytes_at(name, b".so", name.len() - 3) || response_contains(name, b".so.")
}
