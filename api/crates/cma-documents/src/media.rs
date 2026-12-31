use crate::media_rules::{
    allowed_media, archive_magic, csv_records, csv_text, declared_office_part, inspect_media,
    native_format, office_relation, office_target, office_xml_size, package_event, verified_media,
    MediaInspection, NativeFormat, PackageAction, PackageEvent, RelationshipAction,
    MAX_OFFICE_XML_BYTES,
};
use cma_runtime_wire::agent_filesystem::valid_path;
use quick_xml::{
    events::{BytesStart, Event},
    name::ResolveResult,
    NsReader,
};
use serde::Deserialize;
use std::io::{Cursor, Read};
use std::path::Path;
use zip::ZipArchive;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const OPAQUE: &str = "application/octet-stream";
const RELATIONSHIPS_NAMESPACE: &[u8] =
    b"http://schemas.openxmlformats.org/package/2006/relationships";
const CONTENT_TYPES_NAMESPACE: &[u8] =
    b"http://schemas.openxmlformats.org/package/2006/content-types";

impl NativeFormat {
    // formal: blocked — std::path::Path::extension and OsStr::to_str supply the extension. str::to_ascii_lowercase supplies the normalized text for native_format. | recognized_extensions_keep_their_exact_attachment_type
    fn for_path(path: &str) -> Option<Self> {
        let extension = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
        native_format(&extension)
    }

    // formal: blocked — inspect_media selects the parser and exact Office main content type. ZipArchive, quick_xml, csv::Reader and serde_json supply the corresponding evidence. | only_matching_office_packages_get_the_native_type
    fn matches(self, bytes: &[u8]) -> bool {
        match inspect_media(self) {
            MediaInspection::Office(content_type) => office_package(bytes, content_type.as_bytes()),
            MediaInspection::Zip => archive(bytes).is_some(),
            MediaInspection::Csv => csv(bytes),
            MediaInspection::Json => json(bytes),
        }
    }
}

/// Validate the shape of a stored marker. The bytes are verified independently.
// formal: blocked — std::path::Path::extension and str::to_ascii_lowercase supply the format through for_path. allowed_media fixes the permitted marker for that observation. | recognized_extensions_keep_their_exact_attachment_type
pub fn allowed(path: &str, media_type: &str) -> bool {
    let kind = if media_type == OPAQUE {
        None
    } else {
        NativeFormat::for_path(path)
    };
    allowed_media(kind, media_type)
}

/// Classify bounded, authorized bytes. Returned types are only for attachments.
// formal: blocked — std::path::Path::extension supplies the extension and the ZIP, XML, CSV and JSON crates decode the content. verified_media returns the native media type only on matching parser evidence. | recognized_extensions_keep_their_exact_attachment_type
pub fn verified(path: &str, bytes: &[u8]) -> &'static str {
    let kind = NativeFormat::for_path(path);
    verified_media(kind, kind.is_some_and(|format| format.matches(bytes)))
}

// formal: blocked — zip::ZipArchive::new checks and opens the decoded archive. archive_magic requires an exact admitted signature before ZIP parsing. | recognized_extensions_keep_their_exact_attachment_type
fn archive(bytes: &[u8]) -> Option<ZipArchive<Cursor<&[u8]>>> {
    if !archive_magic(bytes) {
        return None;
    }
    ZipArchive::new(Cursor::new(bytes)).ok()
}

// formal: blocked — zip::ZipArchive supplies the archive and its entry kinds. quick_xml supplies the relationship and content declarations. Missing metadata or a non-file target refuses. | only_matching_office_packages_get_the_native_type
fn office_package(bytes: &[u8], content_type: &[u8]) -> bool {
    let Some(mut zip) = archive(bytes) else {
        return false;
    };
    let Some(relationships) = read_xml_part(&mut zip, "_rels/.rels") else {
        return false;
    };
    let Some(entry) = office_document_target(&relationships) else {
        return false;
    };
    if zip
        .index_for_name(&entry)
        .and_then(|index| zip.by_index_raw(index).ok())
        .is_none_or(|part| !part.is_file())
    {
        return false;
    }
    read_xml_part(&mut zip, "[Content_Types].xml")
        .is_some_and(|manifest| declares_content_type(&manifest, &entry, content_type))
}

// formal: blocked — zip::ZipArchive::by_name and std::io::Read::take bound the compressed part read. office_xml_size checks both the advertised and delivered byte counts. | office_metadata_size_checks_the_exact_limit
fn read_xml_part(zip: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Option<Vec<u8>> {
    let part = zip.by_name(name).ok()?;
    if !office_xml_size(part.size()) {
        return None;
    }
    // Inspect only the bounded metadata parts without extracting the document.
    let mut xml = Vec::new();
    part.take(MAX_OFFICE_XML_BYTES + 1)
        .read_to_end(&mut xml)
        .ok()?;
    office_xml_size(xml.len() as u64).then_some(xml)
}

// formal: blocked — quick_xml::BytesStart::try_get_attribute supplies the relationship fields. cma_runtime_wire::agent_filesystem::valid_path supplies the canonical relative path verdict. office_relation and office_target enforce unique internal relationships and nonempty relative paths without URI escapes. | only_matching_office_packages_get_the_native_type
fn office_document_target(xml: &[u8]) -> Option<String> {
    let mut target = None;
    package_children(xml, b"Relationships", RELATIONSHIPS_NAMESPACE, |element| {
        if element.local_name().as_ref() != b"Relationship" {
            return Some(());
        }
        let relation = element.try_get_attribute("Type").ok()??;
        let kind = relation.value.as_ref();
        match office_relation(target.is_some(), kind, None) {
            RelationshipAction::Ignore => return Some(()),
            RelationshipAction::Refuse => return None,
            RelationshipAction::ReadTarget => {}
        }
        let mode = element.try_get_attribute("TargetMode").ok()?;
        if office_relation(false, kind, mode.as_ref().map(|value| value.value.as_ref()))
            != RelationshipAction::ReadTarget
        {
            return None;
        }
        let entry = element.try_get_attribute("Target").ok()??;
        let path = std::str::from_utf8(&entry.value).ok()?;
        let path = path.strip_prefix('/').unwrap_or(path);
        if !office_target(path.as_bytes(), valid_path(path)) {
            return None;
        }
        target = Some(path.to_owned());
        Some(())
    })?;
    target
}

// formal: blocked — quick_xml::BytesStart::try_get_attribute supplies each direct Override and its fields. declared_office_part requires a matching content type and refuses a repeated declaration of the same part. | only_matching_office_packages_get_the_native_type
fn declares_content_type(xml: &[u8], entry: &str, content_type: &[u8]) -> bool {
    let mut matched = false;
    let parsed = package_children(xml, b"Types", CONTENT_TYPES_NAMESPACE, |element| {
        if element.local_name().as_ref() != b"Override" {
            return Some(());
        }
        let part = element.try_get_attribute("PartName").ok()??;
        if part.value.strip_prefix(b"/") != Some(entry.as_bytes()) {
            return Some(());
        }
        let declared = element.try_get_attribute("ContentType").ok()??;
        if !declared_office_part(matched, declared.value.as_ref(), content_type) {
            return None;
        }
        matched = true;
        Some(())
    });
    parsed.is_some() && matched
}

// formal: blocked — quick_xml::NsReader::read_resolved_event supplies decoded events and namespace bindings. package_event reduces each observation to a root, child or terminal action. | office_requires_one_closed_package_root
fn package_children(
    xml: &[u8],
    root: &[u8],
    namespace: &[u8],
    mut visit: impl FnMut(BytesStart<'_>) -> Option<()>,
) -> Option<()> {
    let mut reader = NsReader::from_reader(xml);
    reader.config_mut().trim_text(true);
    reader.config_mut().expand_empty_elements = true;
    let mut depth = 0;
    let mut root_closed = false;
    loop {
        let (resolved, event) = reader.read_resolved_event().ok()?;
        let in_package_namespace = matches!(
            resolved,
            ResolveResult::Bound(name) if name.as_ref() == namespace
        );
        let observation = match &event {
            Event::Start(element) => PackageEvent::Start {
                package_namespace: in_package_namespace,
                root_name: element.local_name().as_ref() == root,
            },
            Event::End(_) => PackageEvent::End,
            Event::Decl(_) => PackageEvent::Declaration,
            Event::Comment(_) | Event::PI(_) => PackageEvent::CommentOrInstruction,
            Event::Eof => PackageEvent::Eof,
            _ => PackageEvent::Unsupported,
        };
        match package_event(depth, root_closed, observation) {
            PackageAction::Open => depth = 1,
            PackageAction::Child => {
                let Event::Start(element) = event else {
                    unreachable!("only a start event can be a package child");
                };
                visit(element)?;
                depth += 1;
            }
            PackageAction::Descend => depth += 1,
            PackageAction::Ascend => {
                depth -= 1;
                root_closed = depth == 0;
            }
            PackageAction::Ignore => {}
            PackageAction::Finish => return Some(()),
            PackageAction::Refuse => return None,
        }
    }
}

// formal: blocked — std::str::from_utf8, csv::Reader::byte_records and the JSON parser supply text and record outcomes. csv_text and csv_records enforce the text and record decisions. | csv_requires_complete_records_and_plain_text
fn csv(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let visible = text.trim_start_matches('\u{feff}').trim_start();
    let first_visible = visible.chars().next();
    let parsed_json = matches!(first_visible, Some('{' | '[')) && json(visible.as_bytes());
    if !csv_text(first_visible, parsed_json, text) {
        return false;
    }
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .from_reader(bytes);
    let mut records = reader.byte_records();
    let first_parsed = matches!(records.next(), Some(Ok(_)));
    let remaining_parsed = first_parsed && records.all(|record| record.is_ok());
    csv_records(first_parsed, remaining_parsed)
}

// formal: blocked — serde_json::Deserializer and IgnoredAny supply one parsed value and the exact end-of-input verdict. | recognized_extensions_keep_their_exact_attachment_type
fn json(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let mut reader = serde_json::Deserializer::from_str(text);
    serde::de::IgnoredAny::deserialize(&mut reader).is_ok() && reader.end().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media_rules::media_type;
    use std::io::Write;
    use zip::{write::SimpleFileOptions, ZipWriter};

    #[test]
    fn verifies_csv_and_json_bytes_with_opaque_fallback() {
        for (path, bytes, expected) in [
            (
                "nested/Report.CSV",
                b"name,value\r\n\"quoted, entry\",9\r\n".as_slice(),
                "text/csv",
            ),
            ("one-column.csv", b"heading\nvalue", "text/csv"),
            ("data.json", br#"{"value":9}"#, "application/json"),
            ("data.json", b"{} {}", OPAQUE),
            ("report.csv", br#"{"value":9,"other":1}"#, OPAQUE),
            ("report.csv", b"<html>fake,3</html>", OPAQUE),
            ("report.csv", b"name,value\nno value here\n", OPAQUE),
            ("report.csv", b"head\0er", OPAQUE),
            ("files.csv/entry", b"name,value", OPAQUE),
            ("file.zip", b"PK\x03\x04wrong", OPAQUE),
        ] {
            assert_eq!(verified(path, bytes), expected, "{path}: {bytes:?}");
        }
        assert!(allowed("legacy/report.zip", OPAQUE));
        assert!(allowed("reports/April.ZIP", "application/zip"));
        assert!(!allowed("reports/April.json", "application/zip"));
    }

    #[test]
    fn requires_an_office_package_with_the_matching_main_part() {
        let bytes = office_fixture(
            "application/vnd.ms-word.document.macroEnabled.main+xml",
            &relationship("main/body.xml", "Internal"),
        );
        assert_eq!(verified("macro.docx", &bytes), OPAQUE);
        assert_eq!(verified("wrong.xlsx", &bytes), OPAQUE);
        assert_eq!(verified("archive.zip", &bytes), "application/zip");
    }

    #[test]
    fn office_media_requires_one_internal_relationship_to_the_declared_part() {
        for (file, content_type, verified_type) in [
            (
                "report.docx",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
                media_type(NativeFormat::Word),
            ),
            (
                "report.xlsx",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
                media_type(NativeFormat::Spreadsheet),
            ),
        ] {
            let path = "main/body.xml";
            let actual = relationship(path, "Internal");
            for (relationships, expected) in [
                (actual.clone(), verified_type),
                (relationship("/main/body.xml", "Internal"), verified_type),
                (relationship("missing/body.xml", "Internal"), OPAQUE),
                (relationship(path, "External"), OPAQUE),
                (
                    format!("{actual}{}", relationship("missing/body.xml", "Internal")),
                    OPAQUE,
                ),
                (String::new(), OPAQUE),
            ] {
                assert_eq!(
                    verified(file, &office_fixture(content_type, &relationships)),
                    expected
                );
            }
        }
    }

    fn relationship(target: &str, mode: &str) -> String {
        format!(
            r#"<Relationship Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="{target}" TargetMode="{mode}"/>"#
        )
    }

    #[test]
    fn office_metadata_requires_package_namespaces_and_direct_children() {
        let relation = relationship("main/body.xml", "Internal");
        for (file, content_type, expected) in [
            (
                "report.docx",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
                media_type(NativeFormat::Word),
            ),
            (
                "report.xlsx",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
                media_type(NativeFormat::Spreadsheet),
            ),
        ] {
            let declaration =
                format!(r#"<Override PartName="/main/body.xml" ContentType="{content_type}"/>"#);
            let relationships = package_relationships(&relation);
            let types = package_types(&declaration);
            assert_eq!(
                verified(file, &office_archive(&relationships, &types)),
                expected
            );
            let prefixed_relationships = format!(
                r#"<r:Relationships xmlns:r="{}">{}</r:Relationships>"#,
                std::str::from_utf8(RELATIONSHIPS_NAMESPACE).unwrap(),
                relation.replace("<Relationship ", "<r:Relationship "),
            );
            let prefixed_types = format!(
                r#"<ct:Types xmlns:ct="{}">{}</ct:Types>"#,
                std::str::from_utf8(CONTENT_TYPES_NAMESPACE).unwrap(),
                declaration.replace("<Override ", "<ct:Override "),
            );
            assert_eq!(
                verified(
                    file,
                    &office_archive(&prefixed_relationships, &prefixed_types)
                ),
                expected
            );
            for invalid in [
                format!(r#"<Relationships xmlns="urn:unrelated">{relation}</Relationships>"#),
                package_relationships(&format!("<Notes>{relation}</Notes>")),
                package_relationships(
                    &relation.replace("<Relationship ", r#"<Relationship xmlns="urn:unrelated" "#),
                ),
            ] {
                assert_eq!(
                    verified(file, &office_archive(&invalid, &types)),
                    OPAQUE,
                    "{invalid}"
                );
            }
            for invalid in [
                format!(r#"<Types xmlns="urn:unrelated">{declaration}</Types>"#),
                package_types(&format!("<Notes>{declaration}</Notes>")),
                package_types(
                    &declaration.replace("<Override ", r#"<Override xmlns="urn:unrelated" "#),
                ),
            ] {
                assert_eq!(
                    verified(file, &office_archive(&relationships, &invalid)),
                    OPAQUE,
                    "{invalid}"
                );
            }
        }
    }

    fn office_fixture(content_type: &str, relationships: &str) -> Vec<u8> {
        office_archive(
            &package_relationships(relationships),
            &package_types(&format!(
                r#"<Override PartName="/main/body.xml" ContentType="{content_type}"/>"#
            )),
        )
    }

    fn package_relationships(children: &str) -> String {
        format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{children}</Relationships>"#
        )
    }

    fn package_types(children: &str) -> String {
        format!(
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">{children}</Types>"#
        )
    }

    fn office_archive(relationships: &str, manifest: &str) -> Vec<u8> {
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in [
            ("main/body.xml", b"<test/>".as_slice()),
            ("_rels/.rels", relationships.as_bytes()),
            ("[Content_Types].xml", manifest.as_bytes()),
        ] {
            archive
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            archive.write_all(bytes).unwrap();
        }
        archive.finish().unwrap().into_inner()
    }
}
