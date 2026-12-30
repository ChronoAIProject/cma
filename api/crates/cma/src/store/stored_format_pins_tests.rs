//! Compare the raw BSON of production writers with ordered, typed literal fixtures.
//! Always feed the independent fixture bytes to the reader.
use crate::store::sandbox_mongo::record_bson;
use layer2_core::sandbox::TypedFailure;
use mongodb::bson::{doc, Bson, Document};

pub(super) const NOW: &str = "2026-09-05T00:00:00Z";

pub(super) fn from_bytes(fixture: &Document) -> Document {
    Document::from_reader(fixture.to_vec().unwrap().as_slice()).unwrap()
}

#[track_caller]
pub(super) fn assert_bytes(label: &str, actual: Document, fixture: &Document) {
    let written = actual.to_vec().unwrap();
    let expected = fixture.to_vec().unwrap();
    if written != expected {
        let offset = written
            .iter()
            .zip(&expected)
            .position(|(a, b)| a != b)
            .unwrap_or(written.len().min(expected.len()));
        let start = offset.saturating_sub(4);
        let end = offset + 20;
        panic!(
            "{label} BSON differs at byte {offset} (hex from {start})\nexpected {:02x?}\n  actual {:02x?}",
            &expected[start..end.min(expected.len())],
            &written[start..end.min(written.len())],
        );
    }
}

pub(super) fn failure() -> TypedFailure {
    TypedFailure {
        class: "fixture_failure".into(),
        detail: "synthetic detail".into(),
    }
}

// Tie each tag literal to a constructed variant and require an exhaustive pattern.
macro_rules! tags {
    ($ty:ident { $($variant:ident => $tag:literal),+ $(,)? }) => {{
        let spelling = |value: &$ty| match value { $($ty::$variant => $tag,)+ };
        [$({ let value = $ty::$variant; let tag = spelling(&value); (value, tag) }),+]
    }};
}

macro_rules! verify_tags {
    ($($ty:ident { $($variant:ident => $tag:literal),+ $(,)? }),+ $(,)?) => {
        $(for (value, tag) in tags!($ty { $($variant => $tag),+ }) {
            assert_eq!(record_bson(&value).unwrap(), Bson::String(tag.into()));
            assert_eq!(mongodb::bson::deserialize_from_bson::<$ty>(tag.into()).unwrap(), value);
        })+
    };
}

pub(super) use {tags, verify_tags};

mod lifecycle_tests;
mod sandbox_tests;
pub(super) mod workspace_tests;

#[track_caller]
fn check_fragment<T>(label: &str, value: &T, fixture: &Document)
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let Bson::Document(actual) = record_bson(value).unwrap() else {
        panic!("expected document")
    };
    assert_bytes(label, actual, fixture);
    let decoded: T = mongodb::bson::deserialize_from_document(from_bytes(fixture)).unwrap();
    assert_eq!(&decoded, value, "{label}");
}
