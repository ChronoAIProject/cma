verus! {
use crate::rules::is_prefix;
use vstd::std_specs::iter::IteratorSpec;

pub open spec fn native_format_result(extension: &str, result: Option<NativeFormat>) -> bool {
    &&& (result == Some(NativeFormat::Word)) == (extension@ == "docx"@)
    &&& (result == Some(NativeFormat::Spreadsheet)) == (extension@ == "xlsx"@)
    &&& (result == Some(NativeFormat::Csv)) == (extension@ == "csv"@)
    &&& (result == Some(NativeFormat::Zip)) == (extension@ == "zip"@)
    &&& (result == Some(NativeFormat::Json)) == (extension@ == "json"@)
    &&& (result is None) == (extension@ != "docx"@ && extension@ != "xlsx"@
        && extension@ != "csv"@ && extension@ != "zip"@ && extension@ != "json"@)
}

pub open spec fn native_mime(format: NativeFormat) -> Seq<char> {
    match format {
        NativeFormat::Word => "application/vnd.openxmlformats-officedocument.wordprocessingml.document"@,
        NativeFormat::Spreadsheet => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"@,
        NativeFormat::Csv => "text/csv"@,
        NativeFormat::Zip => "application/zip"@,
        NativeFormat::Json => "application/json"@,
    }
}

pub open spec fn media_type_result(format: NativeFormat, result: &str) -> bool {
    result@ == native_mime(format)
}

pub open spec fn inspect_media_result(format: NativeFormat, result: MediaInspection) -> bool {
    &&& match (format, result) {
        (NativeFormat::Word, MediaInspection::Office(value)) => value@ == "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"@,
        (NativeFormat::Spreadsheet, MediaInspection::Office(value)) => value@ == "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"@,
        (NativeFormat::Word | NativeFormat::Spreadsheet, _) => false,
        _ => true,
    }
    &&& (result is Csv) == (format is Csv)
    &&& (result is Zip) == (format is Zip)
    &&& (result is Json) == (format is Json)
}

pub open spec fn allowed_media_result(format: Option<NativeFormat>, supplied: &str, result: bool) -> bool {
    result == (supplied@ == "application/octet-stream"@ || (format is Some && supplied@ == native_mime(format->Some_0)))
}

pub open spec fn verified_media_result(format: Option<NativeFormat>, verified: bool, result: &str) -> bool {
    result@ == if verified && format is Some { native_mime(format->Some_0) } else { "application/octet-stream"@ }
}

pub open spec fn archive_magic_result(bytes: Seq<u8>, result: bool) -> bool {
    result == (is_prefix(bytes, b"PK\x03\x04"@) || is_prefix(bytes, b"PK\x05\x06"@))
}

pub open spec fn exact_bytes(bytes: Seq<u8>, expected: Seq<u8>) -> bool {
    bytes.len() == expected.len() && is_prefix(bytes, expected)
}

pub open spec fn declared_office_part_result(already_declared: bool, content_type: Seq<u8>, expected: Seq<u8>, result: bool) -> bool {
    result == (!already_declared && exact_bytes(content_type, expected))
}

pub open spec fn office_xml_size_result(bytes: u64, result: bool) -> bool {
    result == (bytes <= 65_536)
}

pub open spec fn office_element_result(name: Seq<u8>, result: OfficeElement) -> bool {
    let relationship = exact_bytes(name, b"Relationship"@);
    let declared = exact_bytes(name, b"Override"@);
    &&& (result is Relationship) == relationship
    &&& (result is Override) == declared
    &&& (result is Other) == (!relationship && !declared)
}

pub open spec fn office_part_path_result(raw: Seq<u8>, result: Seq<u8>) -> bool {
    result == if raw.len() > 0 && raw[0] == b'/' {
        raw.subrange(1, raw.len() as int)
    } else {
        raw
    }
}

pub open spec fn office_override_entry_result(part: Seq<u8>, entry: Seq<u8>, result: bool) -> bool {
    result == (part.len() > 0 && part[0] == b'/'
        && exact_bytes(part.subrange(1, part.len() as int), entry))
}

pub open spec fn office_declaration_result(
    previous: Option<OfficeDeclaration>, actual: Seq<u8>, expected: Seq<u8>,
    result: Option<OfficeDeclaration>,
) -> bool {
    (result is Some) == (previous is None && exact_bytes(actual, expected))
}

pub open spec fn office_manifest_result(parsed: Option<()>, matched: Option<OfficeDeclaration>, result: bool) -> bool {
    result == (parsed is Some && matched is Some)
}

pub open spec fn office_main_file_result(entry_is_file: Option<bool>, result: Option<OfficeMainFile>) -> bool {
    (result is Some) == (entry_is_file == Some(true))
}

pub open spec fn office_package_result(target: Option<OfficeMainFile>, manifest: Option<bool>, result: bool) -> bool {
    result == (target is Some && manifest == Some(true))
}

pub open spec fn office_relation_result(selected: bool, kind: &[u8], mode: Option<&[u8]>, result: RelationshipAction) -> bool {
    let main = exact_bytes(kind@, b"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument"@)
        || exact_bytes(kind@, b"http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument"@);
    let internal = mode is None || exact_bytes(mode->Some_0@, b"Internal"@);
    &&& (result is Ignore) == !main
    &&& (result is ReadTarget) == (main && !selected && internal)
}

pub open spec fn uri_byte(value: u8) -> bool {
    value == b':' || value == b'?' || value == b'#' || value == b'%' || value == b'&'
}

pub open spec fn office_target_result(path: Seq<u8>, filesystem_valid: bool, result: bool) -> bool {
    result == (path.len() > 0 && filesystem_valid
        && forall|i: int| 0 <= i < path.len() ==> !uri_byte(#[trigger] path[i]))
}

pub open spec fn forbidden_csv_scalar(symbol: char) -> bool {
    let control = '\0' <= symbol <= '\u{1f}' || '\u{7f}' <= symbol <= '\u{9f}';
    control && symbol != '\n' && symbol != '\r' && symbol != '\t'
}

pub open spec fn csv_scalars(text: Seq<char>, remaining: Seq<char>, accepted: bool) -> bool {
    let consumed = text.len() - remaining.len();
    &&& 0 <= consumed <= text.len()
    &&& remaining =~= text.skip(consumed)
    &&& accepted == (forall|i: int| 0 <= i < consumed ==> !forbidden_csv_scalar(#[trigger] text[i]))
}

pub open spec fn csv_visible_prefix(text: Seq<char>, after_bom: int, consumed: int) -> bool {
    &&& 0 <= after_bom <= consumed <= text.len()
    &&& forall|i: int| 0 <= i < after_bom ==> #[trigger] text[i] == '\u{feff}'
    &&& (after_bom < consumed ==> text[after_bom] != '\u{feff}')
    &&& forall|i: int| after_bom <= i < consumed ==> (#[trigger] text[i]).is_whitespace()
}

pub open spec fn csv_visible_position(text: Seq<char>, after_bom: int, first: int) -> bool {
    &&& csv_visible_prefix(text, after_bom, first)
    &&& (after_bom < text.len() ==> text[after_bom] != '\u{feff}')
    &&& (first < text.len() ==> !text[first].is_whitespace())
}

pub open spec fn csv_first_visible_at(text: Seq<char>, first: int) -> Option<char> {
    if first < text.len() { Some(text[first]) } else { None }
}

pub open spec fn csv_first_visible_result(text: Seq<char>, result: Option<(char, &[u8])>) -> bool {
    exists|after_bom: int, first: int| {
        &&& #[trigger] csv_visible_position(text, after_bom, first)
        &&& match result {
            Some((scalar, tail)) => csv_first_visible_at(text, first) == Some(scalar)
                && tail@ == vstd::utf8::encode_utf8(text.skip(first)),
            None => first == text.len(),
        }
    }
}

pub open spec fn csv_needs_json(visible: Option<char>) -> bool {
    visible == Some('{') || visible == Some('[')
}

pub open spec fn csv_json_probe_result(text: Seq<char>, result: Option<&[u8]>) -> bool {
    exists|after_bom: int, first: int| {
        &&& #[trigger] csv_visible_position(text, after_bom, first)
        &&& (result is Some) == csv_needs_json(csv_first_visible_at(text, first))
        &&& (result is Some ==> result->Some_0@ == vstd::utf8::encode_utf8(text.skip(first)))
    }
}

pub open spec fn csv_text_result(parsed_json: Option<bool>, text: &str, result: bool) -> bool {
    exists|after_bom: int, first: int| {
        let visible = csv_first_visible_at(text@, first);
        &&& #[trigger] csv_visible_position(text@, after_bom, first)
        &&& result == (visible != Some('<')
            && (!csv_needs_json(visible) || parsed_json == Some(false))
            && forall|i: int| 0 <= i < text@.len() ==> !forbidden_csv_scalar(#[trigger] text@[i]))
    }
}

pub open spec fn csv_records_result(first_parsed: bool, remaining_parsed: bool, result: bool) -> bool {
    result == (first_parsed && remaining_parsed)
}

pub open spec fn package_start_result(
    name: Seq<u8>, root: Seq<u8>, namespace: Option<&[u8]>, expected: Seq<u8>, result: PackageEvent,
) -> bool {
    match result {
        PackageEvent::Start { package_namespace, root_name } => {
            &&& package_namespace == (namespace is Some && exact_bytes(namespace->Some_0@, expected))
            &&& root_name == exact_bytes(name, root)
        },
        _ => false,
    }
}

pub open spec fn package_event_result(depth: usize, closed: bool, event: PackageEvent, result: PackageAction) -> bool {
    let start = event is Start;
    let (package_namespace, root_name) = match event {
        PackageEvent::Start { package_namespace, root_name } => (package_namespace, root_name),
        _ => (false, false),
    };
    &&& (result is Open) == (depth == 0 && !closed && package_namespace && root_name)
    &&& (result is Child) == (depth == 1 && package_namespace)
    &&& (result is Descend) == (start && (depth > 1 || (depth == 1 && !package_namespace)))
    &&& (result is Ascend) == (event is End && depth > 0)
    &&& (result is Ignore) == (event is CommentOrInstruction || (event is Declaration && depth == 0 && !closed))
    &&& (result is Finish) == (event is Eof && closed)
}

pub(crate) open spec fn package_step_result(depth: usize, closed: bool, event: PackageEvent, result: PackageStep) -> bool {
    let full = depth == usize::MAX && event is Start;
    if full {
        &&& result.action is Refuse
        &&& result.depth == depth
        &&& result.closed == closed
    } else {
        let down = result.action is Open || result.action is Child || result.action is Descend;
        let up = result.action is Ascend;
        &&& package_event_result(depth, closed, event, result.action)
        &&& result.depth as int == depth as int + if down { 1int } else if up { -1int } else { 0int }
        &&& result.closed == if up { depth == 1 } else { closed }
    }
}
}
