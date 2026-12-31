use crate::agent_artifact_requests::{InvalidAgentArtifactRequest, MAX_ARTIFACT_PAGE};
use crate::deliverable_reference::InvalidDeliverableReference;
use crate::rules::{byte_prefix, digest_bytes, id_bytes, lower_hex};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const MARKER_PREFIX: &str = "<!--cma-deliverable:v1:";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const MARKER_SUFFIX: &str = "-->";

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deliverable_reference_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_ARTIFACT_BYTES: usize = 1024 * 1024;

/// Rule — Only the bytes returned by the identity serializer can enter the digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_identity_bytes_result(encoded, result)))]
pub fn delivery_identity_bytes<E>(
    encoded: Result<Vec<u8>, E>,
) -> Result<Vec<u8>, InvalidDeliverableReference> {
    match encoded {
        Ok(bytes) => Ok(bytes),
        Err(_) => Err(InvalidDeliverableReference),
    }
}

/// Rule — An artifact ID has the literal art_ prefix and 64 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_id_result(id, result)))]
pub fn valid_artifact_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 68
        && crate::rules::byte_prefix(bytes, b"art_")
        && lower_hex(&bytes[4..bytes.len()], 64)
}

/// Rule — A name is already trimmed, uses 1 to 160 UTF-8 bytes, and has no control or path separator.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_name_result(name, result)))]
pub(crate) fn artifact_name(name: &str) -> bool {
    let name_bytes = name.as_bytes();
    if name_bytes.is_empty() || name_bytes.len() > 160 || name == "." || name == ".." {
        return false;
    }
    let mut edges = name.chars();
    if let Some(first) = edges.next() {
        if first.is_whitespace() || edges.next_back().unwrap_or(first).is_whitespace() {
            return false;
        }
    }
    let mut unsafe_character = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(scalars =>
        invariant reference_name_scan(name@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter), unsafe_character),
        ensures unsafe_character == reference_name_unsafe(name@, name@.len() as int),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len()
    ))]
    for character in name.chars() {
        unsafe_character |= matches!(character, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '/' | '\\');
    }
    !unsafe_character
}

/// Rule — Reference metadata binds a bounded Agent ID, a safe name and a SHA-256 digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reference_header_result(agent_bytes, name, sha256@, result)))]
pub fn reference_header(agent_bytes: usize, name: &str, sha256: &[u8]) -> bool {
    if agent_bytes == 0 || agent_bytes > 128 {
        return false;
    }
    artifact_name(name) && digest_bytes(sha256)
}

/// Rule — The filename starts after the last slash, or at the beginning if there is none.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_basename_start_result(path@, result)))]
pub(crate) fn file_basename_start(path: &[u8]) -> usize {
    let mut start = path.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        start <= path.len(),
        forall|index: int| start <= index < path.len() ==> #[trigger] path@[index] != b'/',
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

/// Rule — A live file requires a non-root safe path, matching name and media, and bounded size.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_reference_result(path_valid, path_bytes, name, filename, media_allowed, size, limit, result)))]
pub fn live_reference(
    path_valid: bool,
    path_bytes: usize,
    name: &str,
    filename: &str,
    media_allowed: bool,
    size: u64,
    limit: u64,
) -> bool {
    path_valid && path_bytes > 0 && name == filename && media_allowed && size <= limit
}

/// Rule — Only the eight stored artifact media types are admitted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_media_result(media, result)))]
pub(crate) fn artifact_media(media: &str) -> bool {
    media == "text/plain"
        || media == "text/markdown"
        || media == "application/json"
        || media == "application/pdf"
        || media == "application/octet-stream"
        || media == "image/png"
        || media == "image/jpeg"
        || media == "image/webp"
}

/// Rule — An Agent artifact has at least one decoded byte and at most one MiB.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_size_result(size, result)))]
pub(crate) fn artifact_size(size: u64) -> bool {
    1 <= size && size <= MAX_ARTIFACT_BYTES as u64
}

/// Rule — An artifact reference must use its canonical ID, permitted media and nonempty bounded bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_reference_result(id, media, size, result)))]
pub fn artifact_reference(id: &str, media: &str, size: u64) -> bool {
    valid_artifact_id(id) && artifact_size(size) && artifact_media(media)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
// Each full or partial group of three bytes takes four encoded bytes.
const MAX_ARTIFACT_ENCODED_BYTES: usize = (1 + (MAX_ARTIFACT_BYTES - 1) / 3) * 4;

/// Rule — Upload framing must fit padded standard Base64 for the decoded byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_upload_header_result(name, media, encoded_len, result)))]
pub(crate) fn artifact_upload_header(
    name: &str,
    media: &str,
    encoded_len: usize,
) -> bool {
    artifact_name(name)
        && artifact_media(media)
        && encoded_len <= MAX_ARTIFACT_ENCODED_BYTES
}

/// Rule — Retain decoded bytes only when their size and canonical spelling are valid.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_upload_content_result(bytes@, encoded, supplied, result)))]
pub(crate) fn artifact_upload_content(bytes: &[u8], encoded: &str, supplied: &str) -> bool {
    artifact_size(bytes.len() as u64) && encoded == supplied
}

/// Rule — A page takes 1 to 50 entries and any cursor must be a complete artifact ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_page_request_result(limit, cursor, result)))]
pub(crate) fn artifact_page_request(
    limit: u16,
    cursor: Option<&str>,
) -> Result<(), InvalidAgentArtifactRequest> {
    if limit == 0 || limit > MAX_ARTIFACT_PAGE {
        return Err(InvalidAgentArtifactRequest);
    }
    match cursor {
        None => Ok(()),
        Some(id) if valid_artifact_id(id) => Ok(()),
        Some(_) => Err(InvalidAgentArtifactRequest),
    }
}

/// Rule — A document reference binds its ID, a positive revision, Markdown and nonempty bounded bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_reference_result(id@, revision, media, size, result)))]
pub fn document_reference(id: &[u8], revision: u64, media: &str, size: u64) -> bool {
    id_bytes(id, b"doc_")
        && revision > 0
        && media == "text/markdown"
        && 1 <= size
        && size <= crate::rules::MAX_DOCUMENT_BYTES as u64
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum ReferenceResource<'a> {
    LiveFile {
        path: &'a str,
        path_valid: bool,
        media_allowed: bool,
        limit: u64,
    },
    AgentArtifact { id: &'a str },
    Document { id: &'a str, revision: u64 },
}

/// Rule — Validate the actual resource variant using its own identity and media policy.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reference_resource_result(resource, name, media, size, result)))]
pub(crate) fn reference_resource(
    resource: ReferenceResource<'_>,
    name: &str,
    media: &str,
    size: u64,
) -> bool {
    match resource {
        ReferenceResource::LiveFile { path, path_valid, media_allowed, limit } => {
            let path_bytes = path.as_bytes();
            let start = file_basename_start(path_bytes);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(vstd::utf8::is_char_boundary(path_bytes@, start as int)) by {
                    use vstd::utf8::*;
                    let bytes = path_bytes@;
                    encode_utf8_valid_utf8(path@);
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
            }
            let (_, basename) = path.split_at(start);
            let filename = rendered_file_name(basename);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(encode_utf8(basename@) =~= path_bytes@.skip(start as int));
                assert(reference_basename(path@, start, basename));
                assert((path@.len() > 0) == (path_bytes@.len() > 0));
            }
            live_reference(path_valid, path_bytes.len(), name, &filename, media_allowed, size, limit)
        }
        ReferenceResource::AgentArtifact { id } => artifact_reference(id, media, size),
        ReferenceResource::Document { id, revision } => document_reference(id.as_bytes(), revision, media, size),
    }
}

/// Rule — The base64 payload of a v1 marker has at most 4,096 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marker_length_result(bytes, result)))]
pub fn marker_length(bytes: usize) -> bool {
    bytes <= 4096
}

/// Rule — Return the exact payload of a marker starting at the first byte of the line.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marker_payload_result(line@, result)))]
pub(crate) fn marker_payload(line: &[u8]) -> Option<&[u8]> {
    let prefix = MARKER_PREFIX.as_bytes();
    let suffix = MARKER_SUFFIX.as_bytes();
    if line.len() < suffix.len()
        || line.len() - suffix.len() < prefix.len()
        || !byte_prefix(line, prefix)
    {
        return None;
    }
    let end = line.len() - suffix.len();
    if !byte_prefix(&line[end..line.len()], suffix) {
        return None;
    }
    Some(&line[prefix.len()..end])
}

/// Rule — A live-file v1 marker stores opaque media; other resource media is preserved.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_media_result(live, result)))]
pub fn legacy_media(live: bool) -> Option<&'static str> {
    if live {
        Some(crate::media::OPAQUE)
    } else {
        None
    }
}

/// Rule — Replace control characters and both path separators with the underscore scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_character_result(character, result)))]
pub fn file_character(character: char) -> char {
    if matches!(character, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '/' | '\\') {
        '_'
    } else {
        character
    }
}

/// Rule — A file label retains at most 150 encoded bytes without splitting a scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_name_fits_result(current, next, result)))]
pub fn file_name_fits(current: usize, next: usize) -> bool {
    current <= 150 && next <= 150 - current
}

/// Rule — Copy the longest sanitized prefix that fits in 150 UTF-8 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_name_prefix_result(value, result)))]
pub(crate) fn file_name_prefix(value: &str) -> String {
    let mut result = String::new();
    let mut bytes = 0usize;
    let mut chars = value.chars();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut count = 0int; }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= count <= value@.len(),
            chars.remaining() == value@.skip(count),
            file_name_prefix_shape(value@, count, result@),
            bytes == vstd::utf8::encode_utf8(result@).len(),
            bytes <= 150,
        decreases chars.remaining().len()
    ))]
    loop {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost before = chars.remaining(); }
        let Some(original) = chars.next() else {
            return result;
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(original == value@[count]);
            assert(chars.remaining() =~= value@.skip(count + 1));
        }
        let character = file_character(original);
        let width = character.len_utf8();
        if !file_name_fits(bytes, width) {
            return result;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(before.len() > 0);
            vstd::utf8::encode_utf8_push(result@, character);
        }
        result.push(character);
        bytes += width;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { count = count + 1; }
    }
}

/// Rule — Blank labels and single or double dots use the fixed fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_name_default_result(blank, name, result)))]
pub fn file_name_default(blank: bool, name: &str) -> bool {
    blank || name == "." || name == ".."
}

/// Rule — Trim Unicode whitespace and apply the fallback to blank or reserved labels.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_label_result(raw, result)))]
pub(crate) fn file_label(raw: &str) -> String {
    if file_name_default(false, raw) {
        return "deliverable".to_owned();
    }
    let mut chars = raw.chars();
    let mut result = String::new();
    let mut pending = String::new();
    let mut started = false;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut low = 0int; let ghost mut high = 0int; let ghost mut scanned = 0int; }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(raw@.subrange(0, 0) =~= Seq::<char>::empty());
        assert(raw@.take(0) =~= Seq::<char>::empty());
        assert(file_label_prefix(raw@, low, high, scanned, result@, pending@));
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            raw@ != "."@ && raw@ != ".."@,
            chars.remaining() == raw@.skip(scanned),
            file_label_prefix(raw@, low, high, scanned, result@, pending@),
            started == (low < high),
        decreases chars.remaining().len()
    ))]
    loop {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost before = chars.remaining(); }
        let Some(next) = chars.next() else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(file_label_trim(raw@, low, high)); }
            return if started { result } else { "deliverable".to_owned() };
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(next == raw@[scanned]);
            assert(before.drop_first() =~= raw@.skip(scanned + 1));
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost previous_high = high;
            let ghost previous_result = result@;
            let ghost previous_pending = pending@;
        }
        if next.is_whitespace() {
            if started {
                pending.push(next);
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(raw@.subrange(high, scanned).push(next) =~= raw@.subrange(high, scanned + 1));
                    assert(pending@ =~= raw@.subrange(high, scanned + 1));
                    assert(marker_whitespace(raw@.subrange(high, scanned + 1)));
                }
            } else {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(raw@.take(low).push(next) =~= raw@.take(low + 1));
                    assert(marker_whitespace(raw@.take(low + 1)));
                    low = low + 1;
                    high = high + 1;
                    assert(raw@.subrange(low, high) =~= Seq::<char>::empty());
                    assert(raw@.subrange(high, scanned + 1) =~= Seq::<char>::empty());
                }
            }
        } else {
            result.push_str(pending.as_str());
            result.push(next);
            pending = String::new();
            started = true;
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(previous_result =~= raw@.subrange(low, previous_high));
                assert(previous_pending =~= raw@.subrange(previous_high, scanned));
                assert(raw@.subrange(low, previous_high) + raw@.subrange(previous_high, scanned)
                    =~= raw@.subrange(low, scanned));
                assert(raw@.subrange(low, scanned).push(next) =~= raw@.subrange(low, scanned + 1));
                assert(result@ =~= (previous_result + previous_pending).push(next));
                assert(result@ =~= raw@.subrange(low, scanned + 1));
                high = scanned + 1;
                assert(raw@.subrange(high, scanned + 1) =~= Seq::<char>::empty());
                assert(raw@[low] == next || !raw@[low].is_whitespace());
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            scanned = scanned + 1;
            assert(0 <= low <= high <= scanned <= raw@.len());
            assert(marker_whitespace(raw@.take(low)));
            assert(marker_whitespace(raw@.subrange(high, scanned)));
            assert(if low == high { high == scanned }
                else { !raw@[low].is_whitespace() && !raw@[high - 1].is_whitespace() });
            assert(result@ == raw@.subrange(low, high));
            assert(pending@ == raw@.subrange(high, scanned));
            assert(file_label_prefix(raw@, low, high, scanned, result@, pending@));
        }
    }
}

/// Rule — Render the bounded filename from the original text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rendered_file_name_result(value, result)))]
pub(crate) fn rendered_file_name(value: &str) -> String {
    let prefix = file_name_prefix(value);
    file_label(prefix.as_str())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarkerLine {
    pub fence: Option<(char, usize)>,
    pub read_marker: bool,
}

/// Rule — Fence lines are never marker lines. Matching closures require their opening character, minimum width and blank tail.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marker_line_result(fence, character, count, blank_tail, result)))]
pub fn marker_line(
    fence: Option<(char, usize)>,
    character: char,
    count: usize,
    blank_tail: bool,
) -> MarkerLine {
    if matches!(character, '\x60' | '~') && count >= 3 {
        let fence = match fence {
            Some((opened, width)) if character == opened && count >= width && blank_tail => None,
            Some(open) => Some(open),
            None => Some((character, count)),
        };
        MarkerLine {
            fence,
            read_marker: false,
        }
    } else {
        MarkerLine {
            fence,
            read_marker: fence.is_none(),
        }
    }
}

/// Rule — Ignore leading whitespace, then measure the actual delimiter run and its tail.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marker_fence_line_result(fence, line@, result)))]
pub(crate) fn marker_fence_line(fence: Option<(char, usize)>, line: &str) -> MarkerLine {
    let _bytes = line.as_bytes().len();
    let mut chars = line.chars();
    let character: char;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut indent = 0int; }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant_except_break
            0 <= indent <= line@.len(),
            marker_whitespace(line@.take(indent)),
            chars.remaining() == line@.skip(indent),
        ensures
            marker_first_nonblank(line@, indent),
            indent < line@.len(),
            character == line@[indent],
            chars.remaining() == line@.skip(indent + 1),
        decreases chars.remaining().len()
    ))]
    loop {
        let Some(next) = chars.next() else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(marker_first_nonblank(line@, indent)); }
            return marker_line(fence, ' ', 0, false);
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(next == line@[indent]);
            assert(chars.remaining() =~= line@.skip(indent + 1));
        }
        if !next.is_whitespace() {
            character = next;
            break;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(line@.take(indent).push(next) =~= line@.take(indent + 1));
            assert(marker_whitespace(line@.take(indent + 1))) by {
                assert forall|i: int| 0 <= i < indent + 1 implies
                    (#[trigger] line@.take(indent + 1)[i]).is_whitespace() by {
                    if i < indent {
                        assert(line@.take(indent)[i] == line@.take(indent + 1)[i]);
                    }
                }
            }
            indent = indent + 1;
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost trimmed = line@.skip(indent); }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(character == trimmed[0]); }
    if !matches!(character, '`' | '~') {
        return marker_line(fence, character, 1, false);
    }
    let mut count = 1usize;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(character == line@[indent]);
        assert(trimmed.take(1) =~= seq![character]);
        assert(chars.remaining() =~= trimmed.skip(1));
        assert(line@.take(indent) + trimmed =~= line@);
        vstd::utf8::encode_utf8_concat(line@.take(indent), trimmed);
        assert(encode_scalar('`' as u32).len() == 1) by (compute);
        assert(encode_scalar('~' as u32).len() == 1) by (compute);
        reveal_with_fuel(encode_utf8, 2);
        assert(encode_scalar(character as u32).len() == 1);
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= count <= trimmed.len(),
            marker_first_nonblank(line@, indent),
            trimmed == line@.skip(indent),
            character == trimmed[0],
            chars.remaining() == trimmed.skip(count as int),
            marker_fence_run(trimmed, character, count as int),
            encode_scalar(character as u32).len() == 1,
            encode_utf8(trimmed.take(count as int)).len() == count,
            encode_utf8(trimmed).len() <= _bytes,
        decreases chars.remaining().len()
    ))]
    loop {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost before = chars.remaining(); }
        let Some(next) = chars.next() else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(count == trimmed.len());
                assert(marker_fence_end(trimmed, character, count));
                assert(marker_whitespace(before));
            }
            let step = marker_line(fence, character, count, true);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(marker_fence_after_indent(fence, trimmed, step));
            }
            return step;
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(next == trimmed[count as int]);
            assert(before.drop_first() =~= trimmed.skip(count as int + 1));
        }
        if next != character {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof_decl! { let ghost rest = chars.remaining(); }
            let blank = next.is_whitespace() && chars.all(
                #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == scalar.is_whitespace()))]
                |scalar: char| scalar.is_whitespace(),
            );
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(seq![next] + rest =~= before);
                assert(blank == marker_whitespace(before));
                assert(marker_fence_end(trimmed, character, count));
            }
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(marker_first_nonblank(line@, indent));
            }
            return marker_line(fence, character, count, blank);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = trimmed.take(count as int);
            assert(prefix.push(character) =~= trimmed.take(count as int + 1));
            assert(prefix.push(character) + chars.remaining() =~= trimmed);
            vstd::utf8::encode_utf8_push(prefix, character);
            vstd::utf8::encode_utf8_concat(prefix.push(character), chars.remaining());
            assert(encode_scalar(character as u32).len() == 1);
        }
        count += 1;
    }
}

/// Rule — A decoded marker must bind to the requested Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reference_owner_result(actual, requested, result)))]
pub fn reference_owner(actual: &str, requested: &str) -> bool {
    actual == requested
}

/// Rule — No more than 32 distinct references may be retained.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reference_count_result(count, result)))]
pub fn reference_count(count: usize) -> bool {
    count <= 32
}

/// Ignore an already-kept identity. The first occurrence consumes one slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reference_retention_result(kept@, id@, result)))]
pub fn reference_retention(kept: &[String], id: &str) -> Option<bool> {
    if !reference_count(kept.len()) {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= kept.len(), kept@.len() <= 32,
            !reference_id_seen(kept@, id@, index as int),
        decreases kept.len() - index
    ))]
    while index < kept.len() {
        if kept[index].as_str() == id {
            return Some(false);
        }
        index += 1;
    }
    if reference_count(kept.len() + 1) {
        Some(true)
    } else {
        None
    }
}

/// Rule — Retain the first occurrence by appending its identity and value together.
#[cfg_attr(verus_keep_ghost, verus_spec(
    result =>
    requires old(identities)@.len() == old(references)@.len(),
    ensures retained_reference_result(old(identities)@, final(identities)@,
        old(references)@, final(references)@, id, reference, result)
))]
pub(crate) fn retain_reference<T>(
    identities: &mut Vec<String>,
    references: &mut Vec<T>,
    id: String,
    reference: T,
) -> Option<()> {
    if reference_retention(identities.as_slice(), id.as_str())? {
        identities.push(id);
        references.push(reference);
    }
    Some(())
}
