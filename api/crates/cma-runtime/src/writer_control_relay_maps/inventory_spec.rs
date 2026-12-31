use crate::enforcement::same_bytes;
use crate::writer_map_rules::{writer_cache_mapping_rule, writer_translator_base_rule};
use crate::writer_map_selection::{
    writer_executable_layout_rule, writer_first_exec_rule, writer_first_loader_rule,
    writer_least_base_rule, writer_ocf_image_rule, writer_prefixed_image_rule, writer_split_choice_rule,
};

verus! {

pub open spec fn writer_loader_identity_rule(rows: &[WriterMapRow<'_>], base: Option<u64>, chosen: Option<MapIdentity>) -> bool {
    &&& base is None ==> chosen is None
    &&& base matches Some(address) ==> exists|at: Option<usize>|
        writer_first_loader_rule(rows, address, at)
        && (at is None <==> chosen is None)
        && (at matches Some(index) ==> chosen == Some(rows@[index as int].identity))
}

pub open spec fn writer_candidate_mode_rule(
    rows: &[WriterMapRow<'_>], first: WriterMapRow<'_>, own: (&[u8], MapIdentity),
    candidate: (&[u8], MapIdentity), loader: Option<MapIdentity>, argv0: Option<&[u8]>, chosen: Option<TranslatorMode>,
) -> bool {
    let prefixed = argv0 matches Some(argv) && same_bytes(argv@, candidate.0@);
    let original = argv0 matches Some(argv) && same_bytes(argv@, own.0@);
    let original_first = writer_image_matches_rule(own.0, own.1, first.path, first.identity, true);
    let preserving = !prefixed && original && original_first && !same_bytes(candidate.0@, own.0@)
        && writer_ocf_image_rule(rows, first, candidate, loader, true);
    &&& (chosen is None) <==> !(prefixed || preserving)
    &&& chosen matches Some(mode) ==> ((mode is Prefixed) <==> prefixed)
}

pub open spec fn writer_selected_prefixed_rule(
    rows: &[WriterMapRow<'_>], first: WriterMapRow<'_>, own: (&[u8], MapIdentity),
    loader: Option<MapIdentity>, argv0: Option<&[u8]>, at: Option<usize>, chosen: Option<WriterImageChoice<'_>>,
) -> bool {
    &&& at is None ==> chosen is None
    &&& at matches Some(index) ==> {
        let found = rows@[index as int];
        let candidate = (found.path, found.identity);
        &&& writer_candidate_mode_rule(rows, first, own, candidate, loader, argv0,
            if chosen is Some { Some(chosen->Some_0.2) } else { None })
        &&& chosen matches Some(image) ==> image.0@ == found.path@ && image.1 == found.identity
    }
}

pub open spec fn writer_original_first_rule(
    rows: &[WriterMapRow<'_>], first: WriterMapRow<'_>, own: (&[u8], MapIdentity),
    loader: Option<MapIdentity>, argv0: Option<&[u8]>, chosen: Option<WriterImageChoice<'_>>,
) -> bool {
    exists|at: Option<usize>| writer_prefixed_image_rule(rows, own.1, loader, at)
        && writer_selected_prefixed_rule(rows, first, own, loader, argv0, at, chosen)
}

pub open spec fn writer_selected_split_rule(
    rows: &[WriterMapRow<'_>], first: WriterMapRow<'_>, loader: Option<MapIdentity>,
    at: Option<usize>, chosen: Option<WriterImageChoice<'_>>,
) -> bool {
    &&& at is None ==> chosen is None
    &&& at matches Some(index) ==> {
        let found = rows@[index as int];
        let candidate = (found.path, found.identity);
        &&& (chosen is Some) <==> writer_ocf_image_rule(rows, first, candidate, loader, true)
        &&& chosen matches Some(image) ==> image.0@ == found.path@ && image.1 == found.identity
            && image.2 == TranslatorMode::PreservesArgv0
    }
}

pub open spec fn writer_interpreter_first_rule(
    rows: &[WriterMapRow<'_>], first: WriterMapRow<'_>, own: (&[u8], MapIdentity),
    loader: Option<MapIdentity>, argv0: Option<&[u8]>, chosen: Option<WriterImageChoice<'_>>,
) -> bool {
    let direct = writer_ocf_image_rule(rows, first, own, loader, true);
    &&& direct ==> (chosen matches Some(image) && image.0@ == own.0@ && image.1 == own.1
        && image.2 == TranslatorMode::PreservesArgv0)
    &&& !direct ==> exists|at: Option<usize>| writer_split_choice_rule(rows, first, own, loader, argv0, at)
        && writer_selected_split_rule(rows, first, loader, at, chosen)
}

pub open spec fn writer_first_program_rule(
    rows: &[WriterMapRow<'_>], first: WriterMapRow<'_>, own: (&[u8], MapIdentity),
    loader: Option<MapIdentity>, argv0: Option<&[u8]>, chosen: Option<WriterImageChoice<'_>>,
) -> bool {
    &&& writer_executable_layout_rule(Some(first), own.1, WriterExecutableLayout::Refuse)
        ==> chosen is None
    &&& writer_executable_layout_rule(Some(first), own.1, WriterExecutableLayout::OwnFirst)
        ==> writer_original_first_rule(rows, first, own, loader, argv0, chosen)
    &&& writer_executable_layout_rule(Some(first), own.1, WriterExecutableLayout::InterpreterFirst)
        ==> writer_interpreter_first_rule(rows, first, own, loader, argv0, chosen)
}

pub open spec fn writer_program_rule(
    rows: &[WriterMapRow<'_>], own: (&[u8], MapIdentity), loader_base: Option<u64>,
    argv0: Option<&[u8]>, program: Option<WriterProgram<'_>>,
) -> bool {
    exists|exec: Option<usize>, loader: Option<MapIdentity>|
        writer_first_exec_rule(rows, exec) && writer_loader_identity_rule(rows, loader_base, loader)
        && (exec is None ==> program is None)
        && (exec matches Some(index) ==> {
            let first = rows@[index as int];
            &&& writer_first_program_rule(rows, first, own, loader, argv0,
                if program is Some { Some(program->Some_0.1) } else { None })
            &&& program matches Some(selected) ==> selected.0 == first
        })
}

pub open spec fn writer_program_base_rule(
    rows: &[WriterMapRow<'_>], first: u64, choice: WriterImageChoice<'_>, selected: Option<u64>,
) -> bool {
    exists|mapped: Option<u64>| writer_least_base_rule(rows, (choice.0, choice.1), mapped)
        && (mapped is None ==> selected is None)
        && (mapped matches Some(base) ==> {
            &&& (selected is Some) <==> writer_translator_base_rule(choice.2, first, base, true)
            &&& selected matches Some(address) ==> address == base
        })
}

pub open spec fn writer_retained_cache_prefix(
    rows: Seq<WriterMapRow<'_>>, base: u64, count: int,
) -> Seq<(u64, u64)>
    decreases count when 0 <= count
{
    if count <= 0 {
        Seq::empty()
    } else {
        let row = rows[count - 1];
        let earlier = writer_retained_cache_prefix(rows, base, count - 1);
        if writer_cache_mapping_rule(row.identity, row.perms, row.path, row.start, base, true) {
            earlier.push((row.start, row.end))
        } else {
            earlier
        }
    }
}

pub open spec fn writer_cache_ranges_rule(rows: &[WriterMapRow<'_>], base: u64, ranges: Seq<(u64, u64)>) -> bool {
    ranges == writer_retained_cache_prefix(rows@, base, rows@.len() as int)
}

}

use crate::writer_map_rules::{writer_image_matches_rule, writer_read_only_mapping_rule};
use crate::writer_map_selection::writer_pinned_first_rule;
use crate::writer_map_parser::{writer_mapping_body_rule, writer_mapping_perms_rule};

verus! {

pub open spec fn writer_final_inventory_rule(
    rows: &[WriterMapRow<'_>], program: Option<WriterProgram<'_>>, inventory: Option<WriterTranslatorInventory<'_>>,
) -> bool {
    &&& program is None ==> inventory is None
    &&& program matches Some((first, choice)) ==> {
        let base = if inventory is Some { Some(inventory->Some_0.base) } else { None };
        &&& writer_program_base_rule(rows, first.start, choice, base)
        &&& inventory matches Some(found) ==> found.path@ == choice.0@ && found.identity == choice.1
            && found.mode == choice.2 && writer_cache_ranges_rule(rows, found.base, found.ranges@)
    }
}

pub open spec fn writer_translator_inventory_rule(
    rows: &[WriterMapRow<'_>], own: (&[u8], MapIdentity), loader_base: Option<u64>, argv0: Option<&[u8]>,
    inventory: Option<WriterTranslatorInventory<'_>>,
) -> bool {
    exists|program: Option<WriterProgram<'_>>| writer_program_rule(rows, own, loader_base, argv0, program)
        && writer_final_inventory_rule(rows, program, inventory)
}

pub open spec fn writer_inventory_first_rule(
    first: Option<WriterMapRow<'_>>, interpreter: (&[u8], MapIdentity), accepted: bool,
) -> bool {
    accepted <==> (first matches Some(row) && writer_pinned_first_rule(row, interpreter, true))
}

pub open spec fn writer_supervisor_maps_rule<T>(parsed: Option<T>, status: Result<T, &str>) -> bool {
    &&& (status is Err) <==> parsed is None
    &&& status matches Ok(rows) ==> parsed == Some(rows)
    &&& status matches Err(detail) ==> detail@ == "malformed supervisor mappings"@
}

pub open spec fn writer_library_outcome_rule<E>(observed: Result<bool, E>, outcome: WriterLibraryOutcome<E>) -> bool {
    &&& (outcome is Retain) <==> observed == Ok(true)
    &&& (outcome is Refuse) <==> observed == Ok(false)
    &&& outcome matches WriterLibraryOutcome::Error(error) ==> observed == Err(error)
}

pub open spec fn writer_translator_row(row: WriterMapRow<'_>, translator: (&[u8], MapIdentity)) -> bool {
    writer_read_only_mapping_rule(row.identity, row.perms, row.path, true)
        && writer_image_matches_rule(translator.0, translator.1, row.path, row.identity, true)
}

pub open spec fn writer_contains_translator_rule(rows: &[WriterMapRow<'_>], translator: (&[u8], MapIdentity), found: bool) -> bool {
    found <==> (exists|i: int| 0 <= i < rows@.len() && writer_translator_row(#[trigger] rows@[i], translator))
}

pub open spec fn writer_first_separator_rule(field: &[u8], delimiter: u8, separator: Option<usize>) -> bool {
    &&& separator matches Some(index) ==> index < field@.len() && field@[index as int] == delimiter
    &&& forall|i: int| 0 <= i < field@.len() && (separator is None || i < separator->Some_0)
        ==> #[trigger] field@[i] != delimiter
}

pub open spec fn writer_perms_field_rule(field: &[u8], authorized: Option<[u8; 4]>) -> bool {
    &&& (authorized is Some) <==> (field@.len() == 4
        && (field@[0] == b'r' || field@[0] == b'-')
        && (field@[1] == b'w' || field@[1] == b'-')
        && (field@[2] == b'x' || field@[2] == b'-')
        && (field@[3] == b'p' || field@[3] == b's'))
    &&& authorized matches Some(bytes) ==> bytes@ == field@
}

pub open spec fn writer_records_boundary_rule(maps: &[u8], boundary: Option<usize>) -> bool {
    &&& boundary is None ==> writer_mapping_body_rule(maps, 0)
    &&& boundary matches Some(end) ==> end > 0 && writer_mapping_body_rule(maps, end)
}

}
