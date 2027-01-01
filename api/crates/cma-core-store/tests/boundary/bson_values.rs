//! One sample of every BSON type, for the functions that accept only some of them.
use mongodb::bson::{
    doc, oid::ObjectId, spec::BinarySubtype, Binary, Bson, DateTime, Decimal128, Document,
    JavaScriptCodeWithScope, Regex, Timestamp,
};

/// The driver offers no constructor for this old type, so it is read from a stored document.
fn db_pointer() -> Bson {
    let mut stored = vec![26, 0, 0, 0, 0x0c, b'v', 0, 2, 0, 0, 0, b'n', 0];
    stored.extend([7; 12]);
    stored.push(0);
    let mut row = Document::from_reader(stored.as_slice()).unwrap();
    row.remove("v").unwrap()
}

/// Every type has one sample, and a flag has both of its values.
pub fn every_value() -> Vec<(&'static str, Bson)> {
    let text = |value: &str| value.to_string();
    vec![
        ("Double", Bson::Double(1.0)),
        ("String", Bson::String(text("1"))),
        ("Array", Bson::Array(vec![Bson::Int32(1)])),
        ("Document", Bson::Document(doc! { "value": 1 })),
        ("false", Bson::Boolean(false)),
        ("true", Bson::Boolean(true)),
        ("Null", Bson::Null),
        (
            "RegularExpression",
            Bson::RegularExpression(Regex {
                pattern: text("1").try_into().unwrap(),
                options: text("i").try_into().unwrap(),
            }),
        ),
        ("JavaScriptCode", Bson::JavaScriptCode(text("1"))),
        (
            "JavaScriptCodeWithScope",
            Bson::JavaScriptCodeWithScope(JavaScriptCodeWithScope {
                code: text("1"),
                scope: doc! {},
            }),
        ),
        ("Int32", Bson::Int32(2)),
        ("Int64", Bson::Int64(3)),
        (
            "Timestamp",
            Bson::Timestamp(Timestamp {
                time: 1,
                increment: 1,
            }),
        ),
        (
            "Binary",
            Bson::Binary(Binary {
                subtype: BinarySubtype::Generic,
                bytes: vec![1],
            }),
        ),
        ("ObjectId", Bson::ObjectId(ObjectId::from_bytes([7; 12]))),
        ("DateTime", Bson::DateTime(DateTime::from_millis(121_000))),
        ("Symbol", Bson::Symbol(text("1"))),
        (
            "Decimal128",
            Bson::Decimal128(Decimal128::from_bytes([0; 16])),
        ),
        ("Undefined", Bson::Undefined),
        ("MaxKey", Bson::MaxKey),
        ("MinKey", Bson::MinKey),
        ("DbPointer", db_pointer()),
    ]
}

/// A new BSON type does not compile until it has a name here.
fn name(value: &Bson) -> &'static str {
    match value {
        Bson::Double(_) => "Double",
        Bson::String(_) => "String",
        Bson::Array(_) => "Array",
        Bson::Document(_) => "Document",
        Bson::Boolean(false) => "false",
        Bson::Boolean(true) => "true",
        Bson::Null => "Null",
        Bson::RegularExpression(_) => "RegularExpression",
        Bson::JavaScriptCode(_) => "JavaScriptCode",
        Bson::JavaScriptCodeWithScope(_) => "JavaScriptCodeWithScope",
        Bson::Int32(_) => "Int32",
        Bson::Int64(_) => "Int64",
        Bson::Timestamp(_) => "Timestamp",
        Bson::Binary(_) => "Binary",
        Bson::ObjectId(_) => "ObjectId",
        Bson::DateTime(_) => "DateTime",
        Bson::Symbol(_) => "Symbol",
        Bson::Decimal128(_) => "Decimal128",
        Bson::Undefined => "Undefined",
        Bson::MaxKey => "MaxKey",
        Bson::MinKey => "MinKey",
        Bson::DbPointer(_) => "DbPointer",
    }
}

#[test]
fn every_bson_type_has_its_own_sample() {
    let values = every_value();
    for (expected, value) in &values {
        assert_eq!(name(value), *expected);
    }
    let names: std::collections::BTreeSet<_> = values.iter().map(|(name, _)| name).collect();
    // 21 types, and the flag counts twice.
    assert_eq!((values.len(), names.len()), (22, 22));
}
