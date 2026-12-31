//! Selection of mapped executable identities and translator exemptions.

use crate::enforcement::{exact_bytes, response_contains};
use crate::writer_map_rules::{
    writer_image_matches, writer_kernel_mapping, writer_loader_address, writer_mapping_anonymous,
    writer_mapping_executable, writer_mapping_file, writer_mapping_writable,
    writer_read_only_mapping, MapIdentity,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("selection_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WriterMapRow<'a> {
    pub path: &'a [u8],
    pub identity: MapIdentity,
    pub perms: [u8; 4],
    pub start: u64,
    pub end: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures writer_first_exec_rule(mappings, first)))]
pub fn writer_first_executable(mappings: &[WriterMapRow<'_>]) -> Option<usize> {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= mappings@.len(),
            forall|j: int| 0 <= j < i ==> (#[trigger] mappings@[j]).perms@[2] != b'x',
        decreases mappings@.len() - i
    ))]
    while i < mappings.len() {
        if writer_mapping_executable(mappings[i].perms) {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures writer_first_loader_rule(mappings, base, first)))]
pub fn writer_first_loader(mappings: &[WriterMapRow<'_>], base: u64) -> Option<usize> {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= mappings@.len(),
            forall|j: int| 0 <= j < i ==> !writer_loader_match(#[trigger] mappings@[j], base),
        decreases mappings@.len() - i
    ))]
    while i < mappings.len() {
        let row = mappings[i];
        if writer_loader_address(row.identity, row.start, base) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Retain the least start address of every segment of the selected image.
#[cfg_attr(verus_keep_ghost, verus_spec(base => ensures writer_least_base_rule(mappings, expected, base)))]
pub fn writer_least_base(
    mappings: &[WriterMapRow<'_>],
    expected: (&[u8], MapIdentity),
) -> Option<u64> {
    let mut first: Option<usize> = None;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= mappings@.len(),
            first is Some ==> first->Some_0 < i
                && writer_row_image(mappings@[first->Some_0 as int], expected),
            forall|j: int| 0 <= j < i && writer_row_image(#[trigger] mappings@[j], expected)
                ==> first is Some && mappings@[first->Some_0 as int].start <= mappings@[j].start,
        decreases mappings@.len() - i
    ))]
    while i < mappings.len() {
        let row = mappings[i];
        if writer_image_matches(expected.0, expected.1, row.path, row.identity) {
            if first.is_none() || row.start < mappings[first.unwrap()].start {
                first = Some(i);
            }
        }
        i += 1;
    }
    match first {
        Some(index) => Some(mappings[index].start),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures writer_prefixed_candidate_rule(row, own, loader, eligible)))]
pub fn writer_prefixed_candidate(
    row: WriterMapRow<'_>,
    own: MapIdentity,
    loader: Option<MapIdentity>,
) -> bool {
    writer_mapping_executable(row.perms)
        && writer_mapping_file(row.identity)
        && row.identity != own
        && loader != Some(row.identity)
        && !response_contains(row.path, b".so")
}

#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures writer_ocf_header_rule(own_path, first, loader, eligible)))]
pub fn writer_ocf_header(
    own_path: &[u8],
    first: WriterMapRow<'_>,
    loader: Option<MapIdentity>,
) -> bool {
    crate::writer_map_rules::writer_clean_path(own_path)
        && !response_contains(own_path, b".so")
        && loader != Some(first.identity)
        && !response_contains(first.path, b".so")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WriterOcfRow {
    Ignore,
    Translator,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures writer_ocf_row_rule(row, first, own, loader, step)))]
pub fn writer_ocf_row(
    row: WriterMapRow<'_>,
    first: WriterMapRow<'_>,
    own: (&[u8], MapIdentity),
    loader: Option<MapIdentity>,
) -> WriterOcfRow {
    if !writer_mapping_executable(row.perms) || !writer_mapping_file(row.identity) {
        return WriterOcfRow::Ignore;
    }
    if !writer_read_only_mapping(row.identity, row.perms, row.path) {
        return WriterOcfRow::Refuse;
    }
    if writer_image_matches(row.path, row.identity, first.path, first.identity) {
        return WriterOcfRow::Ignore;
    }
    if writer_image_matches(row.path, row.identity, own.0, own.1) {
        return if row.start > first.start {
            WriterOcfRow::Translator
        } else {
            WriterOcfRow::Refuse
        };
    }
    if loader == Some(row.identity) || response_contains(row.path, b".so") {
        WriterOcfRow::Ignore
    } else {
        WriterOcfRow::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures writer_split_mapping_rule(candidate, first, loader, eligible)))]
pub fn writer_split_mapping(
    candidate: WriterMapRow<'_>,
    first: WriterMapRow<'_>,
    loader: Option<MapIdentity>,
) -> bool {
    writer_read_only_mapping(candidate.identity, candidate.perms, candidate.path)
        && candidate.start > first.start
        && !exact_bytes(candidate.path, first.path)
        && loader != Some(candidate.identity)
}

#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures writer_pinned_first_rule(first, interpreter, eligible)))]
pub fn writer_pinned_first(first: WriterMapRow<'_>, interpreter: (&[u8], MapIdentity)) -> bool {
    writer_read_only_mapping(first.identity, first.perms, first.path)
        && writer_image_matches(interpreter.0, interpreter.1, first.path, first.identity)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WriterMapStep {
    Translator,
    Retain,
    InspectLibrary,
    CheckCache,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures writer_executable_step_rule(row, interpreter, translator, step)))]
pub fn writer_executable_step(
    row: WriterMapRow<'_>,
    interpreter: (&[u8], MapIdentity),
    translator: (&[u8], MapIdentity),
) -> WriterMapStep {
    if writer_read_only_mapping(row.identity, row.perms, row.path) {
        if writer_image_matches(translator.0, translator.1, row.path, row.identity) {
            WriterMapStep::Translator
        } else if writer_image_matches(interpreter.0, interpreter.1, row.path, row.identity) {
            WriterMapStep::Retain
        } else {
            WriterMapStep::InspectLibrary
        }
    } else if !writer_mapping_writable(row.perms) && writer_kernel_mapping(row.identity, row.path) {
        WriterMapStep::Retain
    } else if writer_mapping_anonymous(row.identity, row.path) {
        WriterMapStep::CheckCache
    } else {
        WriterMapStep::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WriterExecutableLayout {
    Refuse,
    OwnFirst,
    InterpreterFirst,
}

#[cfg_attr(verus_keep_ghost, verus_spec(layout => ensures writer_executable_layout_rule(first, own, layout)))]
pub fn writer_executable_layout(
    first: Option<WriterMapRow<'_>>,
    own: MapIdentity,
) -> WriterExecutableLayout {
    match first {
        Some(first) if writer_read_only_mapping(first.identity, first.perms, first.path) => {
            if first.identity == own {
                WriterExecutableLayout::OwnFirst
            } else {
                WriterExecutableLayout::InterpreterFirst
            }
        }
        _ => WriterExecutableLayout::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(candidate => ensures writer_prefixed_image_rule(rows, own, loader, candidate)))]
pub fn writer_prefixed_image(
    rows: &[WriterMapRow<'_>],
    own: MapIdentity,
    loader: Option<MapIdentity>,
) -> Option<usize> {
    let mut first: Option<usize> = None;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= rows@.len(),
            first is Some ==> first->Some_0 < i
                && writer_prefixed_candidate_rule(rows@[first->Some_0 as int], own, loader, true),
            forall|j: int| 0 <= j < i && writer_prefixed_candidate_rule(#[trigger] rows@[j], own, loader, true)
                ==> first is Some && first->Some_0 <= j && writer_prefixed_compatible(rows@[j], rows@[first->Some_0 as int]),
        decreases rows@.len() - i
    ))]
    while i < rows.len() {
        let row = rows[i];
        if writer_prefixed_candidate(row, own, loader) {
            if !writer_read_only_mapping(row.identity, row.perms, row.path) {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(writer_prefixed_eligible_at(rows@, own, loader, i as int));
                    assert forall|at: int| #[trigger] writer_prefixed_eligible_image(rows@, own, loader, at)
                        implies false by {
                        assert(writer_prefixed_compatible(rows@[i as int], rows@[at]));
                    }
                }
                return None;
            }
            if let Some(existing) = first {
                let anchor = rows[existing];
                if !writer_image_matches(anchor.path, anchor.identity, row.path, row.identity) {
                    #[cfg(verus_keep_ghost)]
                    ::vstd::prelude::proof! {
                        assert(writer_prefixed_eligible_at(rows@, own, loader, existing as int));
                        assert(writer_prefixed_eligible_at(rows@, own, loader, i as int));
                        assert forall|at: int| #[trigger] writer_prefixed_eligible_image(rows@, own, loader, at)
                            implies false by {
                            assert(at <= existing);
                            assert(at < i);
                            assert(existing <= at);
                            assert(at == existing);
                            assert(writer_prefixed_compatible(rows@[i as int], rows@[at]));
                        }
                    }
                    return None;
                }
            } else {
                first = Some(i);
            }
        }
        i += 1;
    }
    first
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures writer_ocf_image_rule(rows, first, own, loader, accepted)))]
pub fn writer_ocf_image(
    rows: &[WriterMapRow<'_>],
    first: WriterMapRow<'_>,
    own: (&[u8], MapIdentity),
    loader: Option<MapIdentity>,
) -> bool {
    if !writer_ocf_header(own.0, first, loader) {
        return false;
    }
    let mut owner_seen = false;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= rows@.len(),
            writer_ocf_header_rule(own.0, first, loader, true),
            owner_seen <==> (exists|j: int| 0 <= j < index
                && writer_ocf_row_rule(#[trigger] rows@[j], first, own, loader, WriterOcfRow::Translator)),
            forall|j: int| 0 <= j < index
                ==> !writer_ocf_row_rule(#[trigger] rows@[j], first, own, loader, WriterOcfRow::Refuse),
        decreases rows@.len() - index
    ))]
    while index < rows.len() {
        match writer_ocf_row(rows[index], first, own, loader) {
            WriterOcfRow::Ignore => {}
            WriterOcfRow::Translator => owner_seen = true,
            WriterOcfRow::Refuse => return false,
        }
        index += 1;
    }
    owner_seen
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures writer_unique_executable_rule(rows, identity, selected)))]
pub fn writer_unique_executable(rows: &[WriterMapRow<'_>], identity: MapIdentity) -> Option<usize> {
    let mut first: Option<usize> = None;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= rows@.len(),
            first is Some ==> first->Some_0 < i && writer_exact_executable(rows@[first->Some_0 as int], identity),
            forall|j: int| 0 <= j < i && writer_exact_executable(#[trigger] rows@[j], identity)
                ==> first == Some(j as usize),
        decreases rows@.len() - i
    ))]
    while i < rows.len() {
        let row = rows[i];
        if writer_mapping_executable(row.perms)
            && writer_mapping_file(row.identity)
            && row.identity == identity
        {
            if first.is_some() {
                return None;
            }
            first = Some(i);
        }
        i += 1;
    }
    first
}

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures writer_known_cache_rule(ranges, start, end, found)))]
pub fn writer_known_cache(ranges: &[(u64, u64)], start: u64, end: u64) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= ranges@.len(),
            forall|j: int| 0 <= j < i ==> #[trigger] ranges@[j] != (start, end),
        decreases ranges@.len() - i
    ))]
    while i < ranges.len() {
        let (range_start, range_end) = ranges[i];
        if range_start == start && range_end == end {
            return true;
        }
        i += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures writer_split_choice_rule(rows, first, own, loader, argv0, selected)))]
pub fn writer_split_choice(
    rows: &[WriterMapRow<'_>],
    first: WriterMapRow<'_>,
    own: (&[u8], MapIdentity),
    loader: Option<MapIdentity>,
    argv0: Option<&[u8]>,
) -> Option<usize> {
    if !crate::writer_map_rules::writer_split_paths(own.0, first.path, argv0) {
        return None;
    }
    let Some(candidate) = writer_unique_executable(rows, own.1) else {
        return None;
    };
    if writer_split_mapping(rows[candidate], first, loader) {
        Some(candidate)
    } else {
        None
    }
}
