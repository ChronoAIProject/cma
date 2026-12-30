use crate::rules::{hex_result, id_bytes_result, is_prefix};
use vstd::std_specs::iter::IteratorSpec;
use vstd::utf8::{encode_scalar, encode_utf8};

verus! {
pub open spec fn artifact_id_result(id: &str, result: bool) -> bool {
    let bytes = vstd::utf8::encode_utf8(id@);
    result == (bytes.len() == 68 && is_prefix(bytes, b"art_"@) && hex_result(bytes.subrange(4, 68), 64, true))
}

pub open spec fn unsafe_filename(character: char) -> bool {
    let code = character as u32;
    code < 32 || 127 <= code < 160 || character == '/' || character == '\\'
}

pub open spec fn reference_name_unsafe(name: Seq<char>, end: int) -> bool {
    exists|index: int| 0 <= index < end && unsafe_filename(#[trigger] name[index])
}

pub open spec fn reference_name_scan(name: Seq<char>, rest: Seq<char>, invalid: bool) -> bool {
    let consumed = name.len() - rest.len();
    &&& 0 <= consumed <= name.len()
    &&& rest =~= name.skip(consumed)
    &&& invalid == reference_name_unsafe(name, consumed)
}

pub open spec fn reference_header_result(agent_bytes: usize, name: &str, sha256: Seq<u8>, result: bool) -> bool {
    result == (1 <= agent_bytes <= 128 && artifact_name_allowed(name) && hex_result(sha256,64,true))
}

pub open spec fn file_basename_start_result(path: Seq<u8>, start: usize) -> bool {
    &&& start <= path.len()
    &&& start > 0 ==> path[start as int - 1] == b'/'
    &&& forall|index: int| start <= index < path.len() ==> #[trigger] path[index] != b'/'
}

pub proof fn basename_starts_on_scalar(path: Seq<char>, start: usize)
    requires file_basename_start_result(encode_utf8(path), start),
    ensures vstd::utf8::is_char_boundary(encode_utf8(path), start as int),
{
    use vstd::utf8::*;
    let bytes = encode_utf8(path);
    encode_utf8_valid_utf8(path);
    if start == 0 || start == bytes.len() {
        is_char_boundary_start_end_of_seq(bytes);
    } else {
        let separator = start as int - 1;
        assert(bytes[separator] == b'/');
        assert(!is_continuation_byte(b'/')) by (compute);
        is_char_boundary_iff_not_is_continuation_byte(bytes, separator);
        valid_utf8_split(bytes, separator);
        let following = bytes.skip(separator);
        assert(following[0] == b'/');
        assert(is_leading_byte_width_1(b'/')) by (compute);
        assert(length_of_first_scalar(following) == 1);
        let tail = pop_first_scalar(following);
        assert(tail =~= bytes.skip(start as int));
        reveal_with_fuel(valid_utf8, 2);
        assert(valid_utf8(tail));
        assert(!is_continuation_byte(tail[0]));
        is_char_boundary_iff_not_is_continuation_byte(bytes, start as int);
    }
}

pub open spec fn live_reference_result(path_valid: bool, path_bytes: usize, name: &str, filename: &str, media_allowed: bool, size: u64, limit: u64, result: bool) -> bool {
    result == (path_valid && path_bytes != 0 && name@ == filename@ && media_allowed && size <= limit)
}
pub open spec fn artifact_reference_result(id: &str, media: &str, size: u64, result: bool) -> bool {
    let known = set!["text/plain"@, "text/markdown"@, "application/json"@, "application/pdf"@,
        "application/octet-stream"@, "image/png"@, "image/jpeg"@, "image/webp"@];
    result == (artifact_id_result(id,true) && 1 <= size <= 1048576 && known.contains(media@))
}
pub open spec fn artifact_name_allowed(name: &str) -> bool {
    let bytes = vstd::utf8::encode_utf8(name@);
    1 <= bytes.len() <= 160 && name@.len() > 0
        && !name@[0].is_whitespace() && !name@.last().is_whitespace()
        && name@ != "."@ && name@ != ".."@
        && !reference_name_unsafe(name@, name@.len() as int)
}

pub open spec fn artifact_name_result(name: &str, result: bool) -> bool {
    result == artifact_name_allowed(name)
}

pub open spec fn artifact_media_values() -> Set<Seq<char>> {
    set!["text/plain"@, "text/markdown"@, "application/json"@, "application/pdf"@,
        "application/octet-stream"@, "image/png"@, "image/jpeg"@, "image/webp"@]
}

pub open spec fn artifact_media_result(media: &str, result: bool) -> bool {
    result == artifact_media_values().contains(media@)
}

pub open spec fn artifact_size_result(size: u64, result: bool) -> bool {
    result == (1 <= size <= 1048576)
}

pub open spec fn artifact_upload_header_result(name: &str, media: &str, encoded_len: usize, result: bool) -> bool {
    result == (artifact_name_allowed(name) && artifact_media_values().contains(media@)
        && encoded_len <= 1398104)
}

pub open spec fn artifact_upload_content_result(bytes: Seq<u8>, encoded: &str, supplied: &str, result: bool) -> bool {
    result == (1 <= bytes.len() <= 1048576 && encoded@ == supplied@)
}

pub open spec fn artifact_page_request_result(
    limit: u16,
    cursor: Option<&str>,
    result: Result<(), InvalidAgentArtifactRequest>,
) -> bool {
    let allowed = 1 <= limit <= 50 && (cursor is None || artifact_id_result(cursor->Some_0, true));
    result == if allowed { Ok(()) } else { Err(InvalidAgentArtifactRequest) }
}

pub open spec fn document_reference_result(id: Seq<u8>, revision: u64, media: &str, size: u64, result: bool) -> bool {
    result == (id_bytes_result(id,b"doc_"@,true) && revision > 0 && media@ == "text/markdown"@ && 1 <= size <= 1048576)
}

pub open spec fn reference_basename(path: Seq<char>, start: usize, basename: &str) -> bool {
    let bytes = encode_utf8(path);
    file_basename_start_result(bytes, start) && encode_utf8(basename@) == bytes.skip(start as int)
}

pub(crate) open spec fn reference_resource_result(resource: ReferenceResource, name: &str, media: &str, size: u64, result: bool) -> bool {
    match resource {
        ReferenceResource::LiveFile { path, path_valid, media_allowed, limit } =>
            exists|start: usize, basename: &str, filename: String| {
                &&& #[trigger] reference_basename(path@, start, basename)
                &&& #[trigger] rendered_file_name_result(basename, filename)
                &&& result == (path_valid && path@.len() > 0
                    && name@ == filename@ && media_allowed && size <= limit)
            },
        ReferenceResource::AgentArtifact { id } => artifact_reference_result(id, media, size, result),
        ReferenceResource::Document { id, revision } =>
            document_reference_result(vstd::utf8::encode_utf8(id@), revision, media, size, result),
    }
}

pub open spec fn marker_length_result(bytes: usize, result: bool) -> bool { result == (bytes <= 4096) }

pub open spec fn marker_payload_result(line: Seq<u8>, result: Option<&[u8]>) -> bool {
    let prefix = b"<!--cma-deliverable:v1:"@;
    let suffix = b"-->"@;
    let end = line.len() - suffix.len();
    let framed = prefix.len() <= end && is_prefix(line, prefix)
        && is_prefix(line.subrange(end, line.len() as int), suffix);
    &&& (result is Some) == framed
    &&& result is Some ==> result->Some_0@ == line.subrange(prefix.len() as int, end)
}

pub open spec fn legacy_media_result(live: bool, result: Option<&str>) -> bool {
    &&& (result is Some) == live
    &&& result is Some ==> result->Some_0@ == "application/octet-stream"@
}
pub open spec fn file_character_result(character: char, result: char) -> bool {
    result == if unsafe_filename(character) { '_' } else { character }
}
pub open spec fn file_name_fits_result(current: usize, next: usize, result: bool) -> bool {
    result == (current as int + next as int <= 150)
}

pub open spec fn sanitized_file_character(value: char) -> char {
    if unsafe_filename(value) { '_' } else { value }
}

pub open spec fn file_name_prefix_shape(value: Seq<char>, count: int, result: Seq<char>) -> bool {
    &&& result.len() == count
    &&& forall|index: int| 0 <= index < count ==>
        #[trigger] result[index] == sanitized_file_character(value[index])
}

pub open spec fn file_name_prefix_result(value: &str, result: String) -> bool {
    let copied = result@.len() as int;
    let bytes = encode_utf8(result@).len();
    &&& copied <= value@.len()
    &&& file_name_prefix_shape(value@, copied, result@)
    &&& bytes <= 150
    &&& copied < value@.len() ==>
        bytes + encode_scalar(sanitized_file_character(value@[copied]) as u32).len() > 150
}

pub open spec fn file_name_default_result(blank: bool, name: &str, result: bool) -> bool {
    result == (blank || name@ == "."@ || name@ == ".."@)
}

pub open spec fn file_label_prefix(
    raw: Seq<char>, low: int, high: int, scanned: int, result: Seq<char>, pending: Seq<char>,
) -> bool {
    &&& 0 <= low <= high <= scanned <= raw.len()
    &&& marker_whitespace(raw.take(low))
    &&& marker_whitespace(raw.subrange(high, scanned))
    &&& (if low == high { high == scanned }
        else { !raw[low].is_whitespace() && !raw[high - 1].is_whitespace() })
    &&& result == raw.subrange(low, high)
    &&& pending == raw.subrange(high, scanned)
}

pub open spec fn file_label_trim(raw: Seq<char>, low: int, high: int) -> bool {
    &&& 0 <= low <= high <= raw.len()
    &&& marker_whitespace(raw.take(low))
    &&& marker_whitespace(raw.skip(high))
    &&& (low == high || (!raw[low].is_whitespace() && !raw[high - 1].is_whitespace()))
}

pub open spec fn file_label_result(raw: &str, result: String) -> bool {
    file_label_text_result(raw@, result@)
}

pub open spec fn file_label_text_result(raw: Seq<char>, result: Seq<char>) -> bool {
    if raw == "."@ || raw == ".."@ {
        result == "deliverable"@
    } else {
        exists|low: int, high: int| #[trigger] file_label_trim(raw, low, high)
            && result == if low == high { "deliverable"@ } else { raw.subrange(low, high) }
    }
}

pub open spec fn rendered_file_name_result(value: &str, result: String) -> bool {
    exists|prefix: String| #[trigger] file_name_prefix_result(value, prefix)
        && file_label_text_result(prefix@, result@)
}

pub open spec fn marker_line_result(fence: Option<(char,usize)>, character: char, count: usize, blank_tail: bool, result: MarkerLine) -> bool {
    let delimiter = count >= 3 && (character == '\x60' || character == '~');
    let closing = delimiter && fence is Some && character == fence->Some_0.0
        && count >= fence->Some_0.1 && blank_tail;
    &&& result.read_marker == (!delimiter && fence is None)
    &&& result.fence == if closing { None }
        else if delimiter && fence is None { Some((character,count)) }
        else { fence }
}

pub open spec fn marker_fence_run(text: Seq<char>, character: char, count: int) -> bool {
    &&& 1 <= count <= text.len()
    &&& forall|index: int| 0 <= index < count ==> #[trigger] text[index] == character
}

pub open spec fn marker_whitespace(text: Seq<char>) -> bool {
    forall|index: int| 0 <= index < text.len() ==> (#[trigger] text[index]).is_whitespace()
}

pub open spec fn marker_fence_end(text: Seq<char>, character: char, count: usize) -> bool {
    marker_fence_run(text, character, count as int)
        && (count == text.len() || text[count as int] != character)
}

pub open spec fn marker_first_nonblank(line: Seq<char>, indent: int) -> bool {
    &&& 0 <= indent <= line.len()
    &&& marker_whitespace(line.take(indent))
    &&& (indent < line.len() ==> !line[indent].is_whitespace())
}

pub open spec fn marker_fence_after_indent(fence: Option<(char, usize)>, text: Seq<char>, result: MarkerLine) -> bool {
    if text.len() == 0 || (text[0] != '`' && text[0] != '~') {
        result.fence == fence && result.read_marker == (fence is None)
    } else {
        exists|count: usize| #[trigger] marker_fence_end(text, text[0], count)
            && marker_line_result(fence, text[0], count, marker_whitespace(text.skip(count as int)), result)
    }
}

pub open spec fn marker_fence_line_result(fence: Option<(char, usize)>, line: Seq<char>, result: MarkerLine) -> bool {
    exists|indent: int| #[trigger] marker_first_nonblank(line, indent)
        && marker_fence_after_indent(fence, line.skip(indent), result)
}

pub open spec fn reference_owner_result(actual: &str, requested: &str, result: bool) -> bool {
    result == (actual@ == requested@)
}
pub open spec fn reference_count_result(count: usize, result: bool) -> bool { result == (count <= 32) }

pub open spec fn reference_id_seen(kept: Seq<String>, id: Seq<char>, end: int) -> bool {
    exists|index: int| 0 <= index < end && (#[trigger] kept[index])@ == id
}

pub open spec fn reference_retention_result(
    kept: Seq<String>, id: Seq<char>, result: Option<bool>,
) -> bool {
    let seen = reference_id_seen(kept, id, kept.len() as int);
    match result {
        Some(true) => kept.len() < 32 && !seen,
        Some(false) => kept.len() <= 32 && seen,
        None => kept.len() > 32 || (kept.len() == 32 && !seen),
    }
}

pub open spec fn retained_reference_result<T>(
    seen: Seq<String>, final_ids: Seq<String>, retained: Seq<T>, final_values: Seq<T>,
    id: String, value: T, result: Option<()>,
) -> bool {
    let repeated = reference_id_seen(seen, id@, seen.len() as int);
    let append = seen.len() < 32 && !repeated;
    &&& seen.len() == retained.len()
    &&& (result is Some) == (append || (seen.len() <= 32 && repeated))
    &&& final_ids == if append { seen.push(id) } else { seen }
    &&& final_values == if append { retained.push(value) } else { retained }
}
}
