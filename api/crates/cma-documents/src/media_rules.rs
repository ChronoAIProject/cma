use crate::media::OPAQUE;
use crate::rules::byte_prefix;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("media_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeFormat {
    Word,
    Spreadsheet,
    Csv,
    Zip,
    Json,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const WORD_MAIN: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
#[cfg_attr(verus_keep_ghost, verus_verify)]
const SHEET_MAIN: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaInspection {
    Office(&'static str),
    Csv,
    Zip,
    Json,
}

/// Rule — Accept exactly the five supported normalized file extensions.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_format_result(extension, result)))]
pub fn native_format(extension: &str) -> Option<NativeFormat> {
    if extension == "docx" {
        Some(NativeFormat::Word)
    } else if extension == "xlsx" {
        Some(NativeFormat::Spreadsheet)
    } else if extension == "csv" {
        Some(NativeFormat::Csv)
    } else if extension == "zip" {
        Some(NativeFormat::Zip)
    } else if extension == "json" {
        Some(NativeFormat::Json)
    } else {
        None
    }
}

/// Rule — Each native format has one stable attachment media type.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures media_type_result(format, result)))]
pub fn media_type(format: NativeFormat) -> &'static str {
    match format {
        NativeFormat::Word => {
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        }
        NativeFormat::Spreadsheet => {
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        }
        NativeFormat::Csv => "text/csv",
        NativeFormat::Zip => "application/zip",
        NativeFormat::Json => "application/json",
    }
}

/// Rule — An Office attachment must be inspected as the expected main document type.
/// All other extensions select only their own parser.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspect_media_result(format, result)))]
pub fn inspect_media(format: NativeFormat) -> MediaInspection {
    match format {
        NativeFormat::Word => MediaInspection::Office(WORD_MAIN),
        NativeFormat::Spreadsheet => MediaInspection::Office(SHEET_MAIN),
        NativeFormat::Csv => MediaInspection::Csv,
        NativeFormat::Zip => MediaInspection::Zip,
        NativeFormat::Json => MediaInspection::Json,
    }
}

/// Rule — A stored attachment marker is opaque or the media type of its recognized extension.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allowed_media_result(format, supplied, result)))]
pub fn allowed_media(format: Option<NativeFormat>, supplied: &str) -> bool {
    if supplied == OPAQUE {
        return true;
    }
    match format {
        Some(format) => supplied == media_type(format),
        None => false,
    }
}

/// Rule — Only successful content verification may return a native media type.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures verified_media_result(format, verified, result)))]
pub fn verified_media(format: Option<NativeFormat>, verified: bool) -> &'static str {
    match format {
        Some(format) if verified => media_type(format),
        _ => OPAQUE,
    }
}

/// Rule — Require either a ZIP local file header or an empty ZIP end-of-directory signature.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_magic_result(bytes@, result)))]
pub fn archive_magic(bytes: &[u8]) -> bool {
    byte_prefix(bytes, b"PK\x03\x04") || byte_prefix(bytes, b"PK\x05\x06")
}

/// Rule — The selected Office part must have exactly one matching declaration.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures declared_office_part_result(already_declared, content_type@, expected@, result)))]
pub fn declared_office_part(already_declared: bool, content_type: &[u8], expected: &[u8]) -> bool {
    !already_declared && content_type.len() == expected.len() && byte_prefix(content_type, expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_OFFICE_XML_BYTES: u64 = 65_536;

/// Rule — Both the ZIP entry header and the decompressed metadata must fit the same limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures office_xml_size_result(bytes, result)))]
pub fn office_xml_size(bytes: u64) -> bool {
    bytes <= MAX_OFFICE_XML_BYTES
}

/// Rule — Visit only the literal relationship and content-override element names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OfficeElement {
    Relationship,
    Override,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures office_element_result(name@, result)))]
pub(crate) fn office_element(name: &[u8]) -> OfficeElement {
    if name.len() == 12 && byte_prefix(name, b"Relationship") {
        OfficeElement::Relationship
    } else if name.len() == 8 && byte_prefix(name, b"Override") {
        OfficeElement::Override
    } else {
        OfficeElement::Other
    }
}

/// Rule — Remove at most one leading slash from a relationship target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures office_part_path_result(raw@, result@)))]
pub(crate) fn office_part_path(raw: &[u8]) -> &[u8] {
    if !raw.is_empty() && raw[0] == b'/' {
        &raw[1..raw.len()]
    } else {
        raw
    }
}

/// Rule — The override identifies the selected archive entry with one literal leading slash.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures office_override_entry_result(part@, entry@, result)))]
pub(crate) fn office_override_entry(part: &[u8], entry: &[u8]) -> bool {
    if part.is_empty() || part[0] != b'/' {
        return false;
    }
    let path = &part[1..part.len()];
    path.len() == entry.len() && byte_prefix(path, entry)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub(crate) struct OfficeDeclaration(());

/// Rule — Retain a matching declaration for the selected part exactly once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures office_declaration_result(previous, actual@, expected@, result)))]
pub(crate) fn office_declaration(
    previous: Option<OfficeDeclaration>,
    actual: &[u8],
    expected: &[u8],
) -> Option<OfficeDeclaration> {
    if declared_office_part(previous.is_some(), actual, expected) {
        Some(OfficeDeclaration(()))
    } else {
        None
    }
}

/// Rule — Accept a declaration only when the root was parsed in full and the part matched.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures office_manifest_result(parsed, matched, result)))]
pub(crate) fn office_manifest(parsed: Option<()>, matched: Option<OfficeDeclaration>) -> bool {
    parsed.is_some() && matched.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub(crate) struct OfficeMainFile(());

/// Rule — Only an existing regular target entry permits a manifest read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures office_main_file_result(entry_is_file, result)))]
pub(crate) fn office_main_file(entry_is_file: Option<bool>) -> Option<OfficeMainFile> {
    if entry_is_file == Some(true) {
        Some(OfficeMainFile(()))
    } else {
        None
    }
}

/// Rule — The archive target and its readable matching manifest must both be present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures office_package_result(target, manifest, result)))]
pub(crate) fn office_package_result_check(target: Option<OfficeMainFile>, manifest: Option<bool>) -> bool {
    target.is_some() && manifest == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelationshipAction {
    Ignore,
    Refuse,
    ReadTarget,
}

/// Rule — Only an office-document relationship may name the main part.
/// An absent mode is internal, and a second main relationship is invalid.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures office_relation_result(selected, kind, mode, result)))]
pub fn office_relation(selected: bool, kind: &[u8], mode: Option<&[u8]>) -> RelationshipAction {
    let transitional =
        b"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
    let strict = b"http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument";
    if !(kind.len() == transitional.len() && byte_prefix(kind, transitional)
        || kind.len() == strict.len() && byte_prefix(kind, strict))
    {
        return RelationshipAction::Ignore;
    }
    if selected {
        return RelationshipAction::Refuse;
    }
    if let Some(mode) = mode {
        if mode.len() != 8 || !byte_prefix(mode, b"Internal") {
            return RelationshipAction::Refuse;
        }
    }
    RelationshipAction::ReadTarget
}

/// Rule — A main part must name a nonempty filesystem path without URI delimiters or escapes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures office_target_result(path@, filesystem_valid, result)))]
pub fn office_target(path: &[u8], filesystem_valid: bool) -> bool {
    if path.is_empty() || !filesystem_valid {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= path.len(), !path.is_empty(), filesystem_valid,
        forall|j: int| 0 <= j < i ==> !uri_byte(#[trigger] path@[j]), decreases path.len() - i))]
    while i < path.len() {
        if matches!(path[i], b':' | b'?' | b'#' | b'%' | b'&') {
            return false;
        }
        i += 1;
    }
    true
}

/// Rule — Remove the initial BOM run, then leading whitespace, and return the
/// next scalar with the original encoded suffix that starts there.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures csv_first_visible_result(text@, result)))]
pub(crate) fn csv_first_visible(text: &str) -> Option<(char, &[u8])> {
    let bytes = text.as_bytes();
    let mut chars = text.chars();
    let mut offset = 0usize;
    let mut reading_bom = true;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut consumed = 0int; let ghost mut after_bom = 0int; }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            chars.remaining() == text@.skip(consumed),
            csv_visible_prefix(text@, after_bom, consumed),
            reading_bom == (after_bom == consumed),
            bytes@ == vstd::utf8::encode_utf8(text@),
            offset == vstd::utf8::encode_utf8(text@.take(consumed)).len(),
            offset <= bytes.len(),
        decreases chars.remaining().len()
    ))]
    loop {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost before = chars.remaining(); }
        let Some(next) = chars.next() else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(consumed == text@.len());
                assert(csv_visible_position(text@, after_bom, consumed));
            }
            return None;
        };
        let width = next.len_utf8();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(before.drop_first() =~= text@.skip(consumed + 1));
            assert(next == text@[consumed]);
            let prefix = text@.take(consumed);
            assert(prefix + before =~= text@);
            assert(prefix.push(next) + chars.remaining() =~= text@);
            assert(prefix.push(next) =~= text@.take(consumed + 1));
            vstd::utf8::encode_utf8_concat(prefix, before);
            vstd::utf8::encode_utf8_concat(prefix.push(next), chars.remaining());
            vstd::utf8::encode_utf8_push(prefix, next);
            assert(bytes@.skip(offset as int) =~= vstd::utf8::encode_utf8(before));
            assert(offset + width <= bytes.len());
        }
        if reading_bom && next == '\u{feff}' {
            offset += width;
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                consumed = consumed + 1;
                after_bom = consumed;
            }
            continue;
        }
        if !next.is_whitespace() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(csv_visible_position(text@, after_bom, consumed));
            }
            return Some((next, &bytes[offset..bytes.len()]));
        }
        reading_bom = false;
        offset += width;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { consumed = consumed + 1; }
    }
}

/// Rule — Only a visible object or array opener needs a JSON parser observation.
/// The parser receives exactly the original bytes from that opener through the end.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures csv_json_probe_result(text@, result)))]
pub(crate) fn csv_json_probe(text: &str) -> Option<&[u8]> {
    match csv_first_visible(text) {
        Some(('{' | '[', suffix)) => Some(suffix),
        _ => None,
    }
}

/// Rule — Refuse XML-like text, JSON objects or arrays, missing JSON observations,
/// and disallowed control characters.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures csv_text_result(parsed_json, text, result)))]
pub fn csv_text(parsed_json: Option<bool>, text: &str) -> bool {
    let first_visible = match csv_first_visible(text) {
        Some((scalar, _)) => Some(scalar),
        None => None,
    };
    if first_visible == Some('<') || (matches!(first_visible, Some('{' | '[')) && parsed_json != Some(false)) {
        return false;
    }
    let mut accepted = true;
    #[cfg_attr(verus_keep_ghost, verus_spec(scalars =>
        invariant csv_scalars(text@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter), accepted),
        ensures accepted == (forall|i: int| 0 <= i < text@.len() ==> !forbidden_csv_scalar(#[trigger] text@[i])),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len()
    ))]
    for symbol in text.chars() {
        accepted &= !matches!(symbol, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}')
            || matches!(symbol, '\n' | '\r' | '\t');
    }
    accepted
}

/// Rule — Both the first record and the rest of the CSV stream must parse successfully.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures csv_records_result(first_parsed, remaining_parsed, result)))]
pub fn csv_records(first_parsed: bool, remaining_parsed: bool) -> bool {
    first_parsed && remaining_parsed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PackageEvent {
    Start {
        package_namespace: bool,
        root_name: bool,
    },
    End,
    Declaration,
    CommentOrInstruction,
    Eof,
    Unsupported,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageAction {
    Open,
    Child,
    Descend,
    Ascend,
    Ignore,
    Finish,
    Refuse,
}

/// Rule — A start tag belongs to the package only with the exact resolved namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures package_start_result(name@, root@, namespace, expected@, result)))]
pub(crate) fn package_start(
    name: &[u8],
    root: &[u8],
    namespace: Option<&[u8]>,
    expected: &[u8],
) -> PackageEvent {
    let package_namespace = match namespace {
        Some(observed) => observed.len() == expected.len() && byte_prefix(observed, expected),
        None => false,
    };
    PackageEvent::Start {
        package_namespace,
        root_name: name.len() == root.len() && byte_prefix(name, root),
    }
}

/// Rule — Require one closed root in the package namespace and visit only its
/// direct children in that namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures package_event_result(depth, closed, event, result)))]
pub fn package_event(depth: usize, closed: bool, event: PackageEvent) -> PackageAction {
    match event {
        PackageEvent::Start {
            package_namespace,
            root_name,
        } => {
            if depth == 0 {
                if !closed && package_namespace && root_name {
                    PackageAction::Open
                } else {
                    PackageAction::Refuse
                }
            } else if depth == 1 && package_namespace {
                PackageAction::Child
            } else {
                PackageAction::Descend
            }
        }
        PackageEvent::End if depth > 0 => PackageAction::Ascend,
        PackageEvent::Declaration if depth == 0 && !closed => PackageAction::Ignore,
        PackageEvent::CommentOrInstruction => PackageAction::Ignore,
        PackageEvent::Eof if closed => PackageAction::Finish,
        _ => PackageAction::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) struct PackageStep {
    pub(crate) action: PackageAction,
    pub(crate) depth: usize,
    pub(crate) closed: bool,
}

/// Rule — Carry the parser action with the exact next depth and root-closed state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures package_step_result(depth, closed, event, result)))]
pub(crate) fn package_step(depth: usize, closed: bool, event: PackageEvent) -> PackageStep {
    let action = package_event(depth, closed, event);
    let (depth, closed) = match action {
        PackageAction::Open => (1, closed),
        PackageAction::Child | PackageAction::Descend => {
            let Some(next) = depth.checked_add(1) else {
                return PackageStep { action: PackageAction::Refuse, depth, closed };
            };
            (next, closed)
        }
        PackageAction::Ascend => (depth - 1, depth == 1),
        _ => (depth, closed),
    };
    PackageStep { action, depth, closed }
}
