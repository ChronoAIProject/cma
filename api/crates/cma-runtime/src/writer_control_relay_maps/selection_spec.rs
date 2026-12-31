use crate::enforcement::{exact_bytes_rule, response_contains_rule};
use crate::writer_map_rules::{
    writer_clean_path_rule, writer_image_matches_rule, writer_kernel_mapping_rule,
    writer_mapping_anonymous_rule, writer_read_only_mapping_rule, writer_split_path_rule,
};

verus! {

pub open spec fn writer_loader_match(row: WriterMapRow<'_>, base: u64) -> bool {
    row.start == base && row.identity.2 > 0
}

pub open spec fn writer_row_image(row: WriterMapRow<'_>, expected: (&[u8], MapIdentity)) -> bool {
    writer_image_matches_rule(expected.0, expected.1, row.path, row.identity, true)
}

pub open spec fn writer_first_exec_rule(mappings: &[WriterMapRow<'_>], first: Option<usize>) -> bool {
    let rows = mappings@;
    &&& first matches Some(i) ==> i < rows.len() && rows[i as int].perms@[2] == b'x'
    &&& forall|j: int| 0 <= j < rows.len() && ((first is None) || j < first->Some_0)
        ==> (#[trigger] rows[j]).perms@[2] != b'x'
}

pub open spec fn writer_first_loader_rule(mappings: &[WriterMapRow<'_>], base: u64, first: Option<usize>) -> bool {
    let rows = mappings@;
    &&& first matches Some(i) ==> i < rows.len() && writer_loader_match(rows[i as int], base)
    &&& forall|j: int| 0 <= j < rows.len() && ((first is None) || j < first->Some_0)
        ==> !writer_loader_match(#[trigger] rows[j], base)
}

pub open spec fn writer_least_base_rule(
    mappings: &[WriterMapRow<'_>], expected: (&[u8], MapIdentity), selected: Option<u64>,
) -> bool {
    let rows = mappings@;
    &&& selected matches Some(base) ==> exists|j: int| 0 <= j < rows.len()
        && writer_row_image(#[trigger] rows[j], expected) && rows[j].start == base
    &&& forall|j: int| 0 <= j < rows.len() && writer_row_image(#[trigger] rows[j], expected)
        ==> selected is Some && selected->Some_0 <= rows[j].start
}

pub open spec fn writer_shared_object_marker(path: &[u8]) -> bool {
    response_contains_rule(path@, b".so"@, true)
}

pub open spec fn writer_prefixed_candidate_rule(
    row: WriterMapRow<'_>, own: MapIdentity, loader: Option<MapIdentity>, eligible: bool,
) -> bool {
    eligible <==> row.perms@[2] == b'x' && row.identity.2 > 0 && row.identity != own
        && loader != Some(row.identity) && !writer_shared_object_marker(row.path)
}

pub open spec fn writer_ocf_header_rule(
    own_path: &[u8], first: WriterMapRow<'_>, loader: Option<MapIdentity>, eligible: bool,
) -> bool {
    eligible <==> (writer_clean_path_rule(own_path, true)
        && !writer_shared_object_marker(own_path)
        && !writer_shared_object_marker(first.path)
        && loader != Some(first.identity))
}

pub open spec fn writer_ocf_row_rule(
    row: WriterMapRow<'_>, first: WriterMapRow<'_>, own: (&[u8], MapIdentity), loader: Option<MapIdentity>, step: WriterOcfRow,
) -> bool {
    let executable_file = row.perms@[2] == b'x' && row.identity.2 > 0;
    let readonly = writer_read_only_mapping_rule(row.identity, row.perms, row.path, true);
    let initial = writer_row_image(row, (first.path, first.identity));
    let target = writer_row_image(row, own);
    let incidental = loader == Some(row.identity) || writer_shared_object_marker(row.path);
    &&& (step is Translator) <==> executable_file && readonly && !initial && target && row.start > first.start
    &&& (step is Ignore) <==> (!executable_file || (readonly && (initial || (!target && incidental))))
}

pub open spec fn writer_split_mapping_rule(
    candidate: WriterMapRow<'_>, first: WriterMapRow<'_>, loader: Option<MapIdentity>, eligible: bool,
) -> bool {
    eligible <==> writer_read_only_mapping_rule(candidate.identity, candidate.perms, candidate.path, true)
        && candidate.start > first.start && !exact_bytes_rule(candidate.path@, first.path@, true)
        && loader != Some(candidate.identity)
}

pub open spec fn writer_pinned_first_rule(first: WriterMapRow<'_>, interpreter: (&[u8], MapIdentity), eligible: bool) -> bool {
    eligible <==> writer_row_image(first, interpreter)
        && writer_read_only_mapping_rule(first.identity, first.perms, first.path, true)
}

pub open spec fn writer_executable_step_rule(
    row: WriterMapRow<'_>, interpreter: (&[u8], MapIdentity), translator: (&[u8], MapIdentity), step: WriterMapStep,
) -> bool {
    let readonly = writer_read_only_mapping_rule(row.identity, row.perms, row.path, true);
    let own = writer_row_image(row, translator);
    let loader = writer_row_image(row, interpreter);
    let kernel = row.perms@[1] != b'w' && writer_kernel_mapping_rule(row.identity, row.path, true);
    let cache = writer_mapping_anonymous_rule(row.identity, row.path, true);
    &&& (step is Translator) <==> readonly && own
    &&& (step is InspectLibrary) <==> readonly && !own && !loader
    &&& (step is Retain) <==> ((readonly && !own && loader) || (!readonly && kernel))
    &&& (step is CheckCache) <==> !readonly && !kernel && cache
}

pub open spec fn writer_executable_layout_rule(
    first: Option<WriterMapRow<'_>>, own: MapIdentity, layout: WriterExecutableLayout,
) -> bool {
    let candidate = first matches Some(row) && writer_read_only_mapping_rule(row.identity, row.perms, row.path, true);
    &&& (layout is Refuse) <==> !candidate
    &&& (layout is OwnFirst) <==> (candidate && first->Some_0.identity == own)
}

pub open spec fn writer_prefixed_compatible(row: WriterMapRow<'_>, anchor: WriterMapRow<'_>) -> bool {
    writer_read_only_mapping_rule(row.identity, row.perms, row.path, true)
        && writer_row_image(row, (anchor.path, anchor.identity))
}

pub open spec fn writer_prefixed_eligible_at(
    rows: Seq<WriterMapRow<'_>>, own: MapIdentity, loader: Option<MapIdentity>, at: int,
) -> bool {
    0 <= at < rows.len() && writer_prefixed_candidate_rule(rows[at], own, loader, true)
}

pub open spec fn writer_prefixed_eligible_image(
    rows: Seq<WriterMapRow<'_>>, own: MapIdentity, loader: Option<MapIdentity>, at: int,
) -> bool {
    writer_prefixed_eligible_at(rows, own, loader, at)
        && (forall|j: int| #[trigger] writer_prefixed_eligible_at(rows, own, loader, j)
            ==> at <= j && writer_prefixed_compatible(rows[j], rows[at]))
}

pub open spec fn writer_prefixed_image_rule(
    rows: &[WriterMapRow<'_>], own: MapIdentity, loader: Option<MapIdentity>, selected: Option<usize>,
) -> bool {
    &&& selected matches Some(at) ==> writer_prefixed_eligible_image(rows@, own, loader, at as int)
    &&& selected is None ==> !(exists|at: int| #[trigger] writer_prefixed_eligible_image(rows@, own, loader, at))
}

pub open spec fn writer_ocf_image_rule(
    rows: &[WriterMapRow<'_>], first: WriterMapRow<'_>, own: (&[u8], MapIdentity), loader: Option<MapIdentity>, accepted: bool,
) -> bool {
    accepted <==> writer_ocf_header_rule(own.0, first, loader, true)
        && (forall|j: int| 0 <= j < rows@.len()
            ==> !writer_ocf_row_rule(#[trigger] rows@[j], first, own, loader, WriterOcfRow::Refuse))
        && (exists|j: int| 0 <= j < rows@.len()
            && writer_ocf_row_rule(#[trigger] rows@[j], first, own, loader, WriterOcfRow::Translator))
}

pub open spec fn writer_exact_executable(row: WriterMapRow<'_>, identity: MapIdentity) -> bool {
    row.identity == identity && row.identity.2 > 0 && row.perms@[2] == b'x'
}

pub open spec fn writer_unique_match(rows: Seq<WriterMapRow<'_>>, identity: MapIdentity, at: int) -> bool {
    0 <= at < rows.len() && writer_exact_executable(rows[at], identity)
        && (forall|j: int| 0 <= j < rows.len() && writer_exact_executable(#[trigger] rows[j], identity) ==> j == at)
}

pub open spec fn writer_unique_executable_rule(
    rows: &[WriterMapRow<'_>], identity: MapIdentity, selected: Option<usize>,
) -> bool {
    &&& selected matches Some(at) ==> writer_unique_match(rows@, identity, at as int)
    &&& selected is None ==> !(exists|at: int| #[trigger] writer_unique_match(rows@, identity, at))
}

pub open spec fn writer_known_cache_rule(ranges: &[(u64, u64)], start: u64, end: u64, found: bool) -> bool {
    found <==> (exists|j: int| 0 <= j < ranges@.len() && #[trigger] ranges@[j] == (start, end))
}

pub open spec fn writer_is_split_choice(
    rows: Seq<WriterMapRow<'_>>, first: WriterMapRow<'_>, own: (&[u8], MapIdentity), loader: Option<MapIdentity>,
    argv0: Option<&[u8]>, at: int,
) -> bool {
    writer_split_path_rule(own.0, first.path, argv0, true) && writer_unique_match(rows, own.1, at)
        && writer_split_mapping_rule(rows[at], first, loader, true)
}

pub open spec fn writer_split_choice_rule(
    rows: &[WriterMapRow<'_>], first: WriterMapRow<'_>, own: (&[u8], MapIdentity), loader: Option<MapIdentity>,
    argv0: Option<&[u8]>, selected: Option<usize>,
) -> bool {
    &&& selected matches Some(at) ==> writer_is_split_choice(rows@, first, own, loader, argv0, at as int)
    &&& selected is None ==> !(exists|at: int| #[trigger] writer_is_split_choice(rows@, first, own, loader, argv0, at))
}

}
