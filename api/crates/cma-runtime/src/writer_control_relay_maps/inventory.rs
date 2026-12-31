//! Complete mapped program selection and retained writer executable inventory.

use crate::writer_map_rules::{
    writer_argv_mode, writer_cache_mapping, writer_translator_base, MapIdentity, TranslatorMode,
    WriterArgvMode,
};
use crate::writer_map_selection::{
    writer_executable_layout, writer_first_executable, writer_first_loader, writer_least_base,
    writer_ocf_image, writer_prefixed_image, writer_split_choice, WriterExecutableLayout,
    WriterMapRow,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inventory_spec.rs");

pub type WriterImageChoice<'a> = (&'a [u8], MapIdentity, TranslatorMode);
pub type WriterProgram<'a> = (WriterMapRow<'a>, WriterImageChoice<'a>);

#[cfg_attr(verus_keep_ghost, verus_spec(chosen => ensures writer_loader_identity_rule(rows, base, chosen)))]
pub fn writer_loader_identity(rows: &[WriterMapRow<'_>], base: Option<u64>) -> Option<MapIdentity> {
    let Some(base) = base else { return None };
    let Some(index) = writer_first_loader(rows, base) else {
        return None;
    };
    Some(rows[index].identity)
}

#[cfg_attr(verus_keep_ghost, verus_spec(chosen => ensures writer_candidate_mode_rule(rows, first, own, candidate, loader, argv0, chosen)))]
pub fn writer_candidate_mode(
    rows: &[WriterMapRow<'_>],
    first: WriterMapRow<'_>,
    own: (&[u8], MapIdentity),
    candidate: (&[u8], MapIdentity),
    loader: Option<MapIdentity>,
    argv0: Option<&[u8]>,
) -> Option<TranslatorMode> {
    match writer_argv_mode(argv0, own, (first.path, first.identity), candidate.0) {
        WriterArgvMode::Prefixed => Some(TranslatorMode::Prefixed),
        WriterArgvMode::InspectOcf if writer_ocf_image(rows, first, candidate, loader) => {
            Some(TranslatorMode::PreservesArgv0)
        }
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(chosen => ensures writer_original_first_rule(rows, first, own, loader, argv0, chosen)))]
pub fn writer_original_first<'a>(
    rows: &[WriterMapRow<'a>],
    first: WriterMapRow<'a>,
    own: (&[u8], MapIdentity),
    loader: Option<MapIdentity>,
    argv0: Option<&[u8]>,
) -> Option<WriterImageChoice<'a>> {
    let index = writer_prefixed_image(rows, own.1, loader);
    let Some(index) = index else { return None };
    let candidate = rows[index];
    let mode = writer_candidate_mode(
        rows,
        first,
        own,
        (candidate.path, candidate.identity),
        loader,
        argv0,
    );
    match mode {
        Some(mode) => Some((candidate.path, candidate.identity, mode)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(chosen => ensures writer_interpreter_first_rule(rows, first, own, loader, argv0, chosen)))]
pub fn writer_interpreter_first<'a>(
    rows: &[WriterMapRow<'a>],
    first: WriterMapRow<'a>,
    own: (&'a [u8], MapIdentity),
    loader: Option<MapIdentity>,
    argv0: Option<&[u8]>,
) -> Option<WriterImageChoice<'a>> {
    if writer_ocf_image(rows, first, own, loader) {
        return Some((own.0, own.1, TranslatorMode::PreservesArgv0));
    }
    let index = writer_split_choice(rows, first, own, loader, argv0);
    let selected = match index {
        Some(index) => {
            let candidate = rows[index];
            if writer_ocf_image(rows, first, (candidate.path, candidate.identity), loader) {
                Some((
                    candidate.path,
                    candidate.identity,
                    TranslatorMode::PreservesArgv0,
                ))
            } else {
                None
            }
        }
        None => None,
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(writer_selected_split_rule(rows, first, loader, index, selected));
        assert(writer_split_choice_rule(rows, first, own, loader, argv0, index));
        assert(exists|at: Option<usize>| writer_split_choice_rule(rows, first, own, loader, argv0, at)
            && writer_selected_split_rule(rows, first, loader, at, selected));
    }
    selected
}

#[cfg_attr(verus_keep_ghost, verus_spec(program => ensures writer_program_rule(rows, own, loader_base, argv0, program)))]
pub fn writer_program<'a>(
    rows: &[WriterMapRow<'a>],
    own: (&'a [u8], MapIdentity),
    loader_base: Option<u64>,
    argv0: Option<&[u8]>,
) -> Option<WriterProgram<'a>> {
    let loader = writer_loader_identity(rows, loader_base);
    let executable = writer_first_executable(rows);
    let Some(index) = executable else { return None };
    let first = rows[index];
    let chosen = match writer_executable_layout(Some(first), own.1) {
        WriterExecutableLayout::Refuse => None,
        WriterExecutableLayout::OwnFirst => writer_original_first(rows, first, own, loader, argv0),
        WriterExecutableLayout::InterpreterFirst => {
            writer_interpreter_first(rows, first, own, loader, argv0)
        }
    };
    match chosen {
        Some(choice) => Some((first, choice)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures writer_program_base_rule(rows, first, choice, selected)))]
pub fn writer_program_base(
    rows: &[WriterMapRow<'_>],
    first: u64,
    choice: WriterImageChoice<'_>,
) -> Option<u64> {
    let base = writer_least_base(rows, (choice.0, choice.1));
    let Some(base) = base else { return None };
    if writer_translator_base(choice.2, first, base) {
        Some(base)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ranges => ensures writer_cache_ranges_rule(rows, base, ranges@)))]
pub fn writer_cache_ranges(rows: &[WriterMapRow<'_>], base: u64) -> Vec<(u64, u64)> {
    let mut ranges = Vec::new();
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            at <= rows@.len(),
            ranges@ == writer_retained_cache_prefix(rows@, base, at as int),
        decreases rows@.len() - at,
    ))]
    while at < rows.len() {
        let row = rows[at];
        if writer_cache_mapping(row.identity, row.perms, row.path, row.start, base) {
            ranges.push((row.start, row.end));
        }
        at += 1;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { reveal_with_fuel(writer_retained_cache_prefix, 2); }
    }
    ranges
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct WriterTranslatorInventory<'a> {
    pub path: &'a [u8],
    pub identity: MapIdentity,
    pub base: u64,
    pub ranges: Vec<(u64, u64)>,
    pub mode: TranslatorMode,
}

#[cfg_attr(verus_keep_ghost, verus_spec(inventory => ensures writer_translator_inventory_rule(rows, own, loader_base, argv0, inventory)))]
pub fn writer_translator_inventory<'a>(
    rows: &[WriterMapRow<'a>],
    own: (&'a [u8], MapIdentity),
    loader_base: Option<u64>,
    argv0: Option<&[u8]>,
) -> Option<WriterTranslatorInventory<'a>> {
    let program = writer_program(rows, own, loader_base, argv0);
    let selected = match program {
        Some((first, choice)) => match writer_program_base(rows, first.start, choice) {
            Some(base) => Some(WriterTranslatorInventory {
                path: choice.0,
                identity: choice.1,
                base,
                ranges: writer_cache_ranges(rows, base),
                mode: choice.2,
            }),
            None => None,
        },
        None => None,
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(writer_final_inventory_rule(rows, program, selected));
        assert(exists|candidate: Option<WriterProgram<'_>>| writer_program_rule(rows, own, loader_base, argv0, candidate)
            && writer_final_inventory_rule(rows, candidate, selected));
    }
    selected
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures writer_inventory_first_rule(first, interpreter, accepted)))]
pub fn writer_inventory_first(
    first: Option<WriterMapRow<'_>>,
    interpreter: (&[u8], MapIdentity),
) -> bool {
    match first {
        Some(row) => crate::writer_map_selection::writer_pinned_first(row, interpreter),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures writer_supervisor_maps_rule(parsed, status)))]
pub fn writer_supervisor_maps<T>(parsed: Option<T>) -> Result<T, &'static str> {
    match parsed {
        Some(maps) => Ok(maps),
        None => Err("malformed supervisor mappings"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WriterLibraryOutcome<E> {
    Retain,
    Refuse,
    Error(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures writer_library_outcome_rule(observed, outcome)))]
pub fn writer_library_outcome<E>(observed: Result<bool, E>) -> WriterLibraryOutcome<E> {
    match observed {
        Ok(true) => WriterLibraryOutcome::Retain,
        Ok(false) => WriterLibraryOutcome::Refuse,
        Err(error) => WriterLibraryOutcome::Error(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures writer_contains_translator_rule(rows, translator, found)))]
pub fn writer_contains_translator(
    rows: &[WriterMapRow<'_>],
    translator: (&[u8], MapIdentity),
) -> bool {
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            at <= rows@.len(),
            forall|i: int| 0 <= i < at ==> !writer_translator_row(#[trigger] rows@[i], translator),
        decreases rows@.len() - at,
    ))]
    while at < rows.len() {
        let row = rows[at];
        if crate::writer_map_rules::writer_read_only_mapping(row.identity, row.perms, row.path)
            && crate::writer_map_rules::writer_image_matches(
                translator.0,
                translator.1,
                row.path,
                row.identity,
            )
        {
            return true;
        }
        at += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(separator => ensures writer_first_separator_rule(field, delimiter, separator)))]
pub fn writer_first_separator(field: &[u8], delimiter: u8) -> Option<usize> {
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            at <= field@.len(),
            forall|i: int| 0 <= i < at ==> #[trigger] field@[i] != delimiter,
        decreases field@.len() - at,
    ))]
    while at < field.len() {
        if field[at] == delimiter {
            return Some(at);
        }
        at += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(authorized => ensures writer_perms_field_rule(field, authorized)))]
pub fn writer_perms_field(field: &[u8]) -> Option<[u8; 4]> {
    if field.len() != 4 {
        return None;
    }
    let perms = [field[0], field[1], field[2], field[3]];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(perms@ =~= field@); }
    if crate::writer_map_parser::writer_mapping_perms(perms) {
        Some(perms)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(boundary => ensures writer_records_boundary_rule(maps, boundary)))]
pub fn writer_records_boundary(maps: &[u8]) -> Option<usize> {
    let body = crate::writer_map_parser::writer_mapping_body(maps);
    if body == 0 {
        None
    } else {
        Some(body)
    }
}
