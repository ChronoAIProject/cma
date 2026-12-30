use cma_documents::media::{allowed, verified, OPAQUE};
use std::io::{Cursor, Write};
use zip::{write::SimpleFileOptions, ZipWriter};

#[test]
fn recognized_extensions_keep_their_exact_attachment_type() {
    for (path, native) in [
        (
            "nested/Report.DoCx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        (
            "nested/Report.XLSX",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
        ("data.CSV", "text/csv"),
        ("data.zip", "application/zip"),
        ("data.Json", "application/json"),
    ] {
        assert!(allowed(path, native));
        assert!(allowed(path, OPAQUE));
        assert!(!allowed(path, "text/plain"));
    }
    assert!(allowed("archive.txt", OPAQUE));
    assert!(!allowed("archive.txt", "application/zip"));
    assert_eq!(verified("data.CSV", b"one,two\n1,2\n"), "text/csv");
    assert_eq!(verified("data.Json", br#"{"ok":true}"#), "application/json");
    assert_eq!(verified("data.Json", b"{} {}"), OPAQUE);
    assert_eq!(verified("data.zip", b"PK"), OPAQUE);
    let empty_zip = ZipWriter::new(Cursor::new(Vec::new()))
        .finish()
        .unwrap()
        .into_inner();
    assert_eq!(verified("data.zip", &empty_zip), "application/zip");
}

#[test]
fn only_matching_office_packages_get_the_native_type() {
    let relation = relationships(&relationship("main/body.xml", ""));
    let content_type = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
    let declaration =
        format!(r#"<Override PartName="/main/body.xml" ContentType="{content_type}"/>"#);
    let make_archive = |declarations: &str| office_archive(&relation, &types(declarations));
    let matching = make_archive(&declaration);
    let strict = relationships(
        &relationship("/main/body.xml", r#" TargetMode="Internal""#).replace(
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument",
            "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument",
        ),
    );
    assert_eq!(
        verified(
            "report.xlsx",
            &office_archive(&strict, &types(&declaration))
        ),
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    );
    let escaped = relationships(&relationship("main/b%6fdy.xml", ""));
    assert_eq!(
        verified(
            "report.xlsx",
            &office_archive(&escaped, &types(&declaration))
        ),
        OPAQUE
    );
    let external_mode = relationships(&relationship("main/body.xml", r#" TargetMode="External""#));
    assert_eq!(
        verified(
            "report.xlsx",
            &office_archive(&external_mode, &types(&declaration))
        ),
        OPAQUE
    );
    assert_eq!(
        verified("report.xlsx", &matching),
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    );
    assert_eq!(verified("report.docx", &matching), OPAQUE);
    assert_eq!(
        verified("report.xlsx", &make_archive(&declaration.repeat(2))),
        OPAQUE
    );
}

#[test]
fn office_metadata_size_checks_the_exact_limit() {
    let relation = relationships(&relationship("main/body.xml", ""));
    let declaration = word_declaration();
    for (size, expected) in [
        (
            65_536,
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        (65_537, OPAQUE),
    ] {
        let comment_len = size - types(&declaration).len() - "<!---->".len();
        let manifest = types(&format!("{declaration}<!--{}-->", "x".repeat(comment_len)));
        assert_eq!(manifest.len(), size);
        assert_eq!(
            verified("report.docx", &office_archive(&relation, &manifest)),
            expected
        );
    }
}

#[test]
fn office_requires_one_closed_package_root() {
    let child = relationship("main/body.xml", "");
    let good = relationships(&child);
    let manifest = types(&word_declaration());
    assert_eq!(
        verified("report.docx", &office_archive(&good, &manifest)),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
    );
    for bad in [
        good.repeat(2),
        good.trim_end_matches("</Relationships>").to_owned(),
        relationships(&format!("<Nested>{child}</Nested>")),
        good.replace("relationships\">", "other\">"),
    ] {
        assert_eq!(
            verified("report.docx", &office_archive(&bad, &manifest)),
            OPAQUE
        );
    }
}

#[test]
fn csv_requires_complete_records_and_plain_text() {
    for (text, expected) in [
        ("\u{feff}first\t,name\nlast,value", "text/csv"),
        ("spacing,label\n[first,value", "text/csv"),
        ("\u{feff}  [1,2]", OPAQUE),
        ("\u{feff}\u{feff}\u{2003}[1,2]", OPAQUE),
        (" \u{feff}[1,2]", "text/csv"),
        ("name\u{0085},value", OPAQUE),
        ("name,value\ninvalid", OPAQUE),
        ("", OPAQUE),
    ] {
        assert_eq!(verified("report.csv", text.as_bytes()), expected);
    }
}

fn relationship(target: &str, mode: &str) -> String {
    format!(
        r#"<Relationship Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="{target}"{mode}/>"#
    )
}

fn relationships(children: &str) -> String {
    format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{children}</Relationships>"#
    )
}

fn types(children: &str) -> String {
    format!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">{children}</Types>"#
    )
}

fn word_declaration() -> String {
    r#"<Override PartName="/main/body.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#.to_owned()
}

fn office_archive(relationships: &str, manifest: &str) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in [
        ("_rels/.rels", relationships),
        ("[Content_Types].xml", manifest),
        ("main/body.xml", "<document/>"),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
