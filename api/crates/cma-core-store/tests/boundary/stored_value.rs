use cma_core_store::stored_value::{
    array, boolean, datetime, document, double, int64, integer, readable, text, StoredNull,
    StoredValue,
};
use mongodb::bson::{doc, Bson, DateTime, Document};

const NULLS: [(StoredNull, bool); 2] = [
    (StoredNull::IsAbsent, true),
    (StoredNull::IsMalformed, false),
];

/// Every reader gives its own type back and refuses every other one.
fn reads<T: std::fmt::Debug + PartialEq>(
    row: &Document,
    own: &[&str],
    read: impl Fn(Option<&Bson>, StoredNull) -> StoredValue<T>,
) {
    for (null, absent) in NULLS {
        assert_eq!(read(row.get("missing"), null), StoredValue::Absent);
        for (field, stored) in row {
            let seen = read(Some(stored), null);
            if own.contains(&field.as_str()) {
                assert!(matches!(seen, StoredValue::Present(_)), "{field}");
            } else if absent && field == "null" {
                assert_eq!(seen, StoredValue::Absent);
            } else {
                assert_eq!(seen, StoredValue::Malformed, "{field}");
            }
        }
    }
}

#[test]
fn an_unreadable_value_is_no_missing_one() {
    let time = DateTime::from_millis(7);
    let row = doc! {
        "time": time, "text": "7", "wide": 7_i64, "narrow": 7_i32, "float": 7.0, "truth": true,
        "row": {"at": 7_i64}, "list": [7_i64], "null": null,
    };
    reads(&row, &["text"], text);
    reads(&row, &["wide"], int64);
    reads(&row, &["wide", "narrow"], integer);
    reads(&row, &["float"], double);
    reads(&row, &["time"], datetime);
    reads(&row, &["truth"], boolean);
    reads(&row, &["row"], document);
    reads(&row, &["list"], array);
    let null = StoredNull::IsMalformed;
    assert_eq!(text(row.get("text"), null), StoredValue::Present("7"));
    assert_eq!(double(row.get("float"), null), StoredValue::Present(7.0));
    assert_eq!(datetime(row.get("time"), null), StoredValue::Present(time));
    for field in ["wide", "narrow"] {
        assert_eq!(integer(row.get(field), null), StoredValue::Present(7));
    }
    let list = array(row.get("list"), null);
    assert_eq!(list, StoredValue::Present(&vec![Bson::Int64(7)]));
    let inner = document(row.get("row"), null);
    assert_eq!(inner, StoredValue::Present(&doc! {"at": 7_i64}));
}

#[test]
fn a_malformed_value_refuses() {
    let absent = StoredValue::<u8>::Absent;
    assert_eq!(readable(absent, "refused"), Ok(None));
    assert_eq!(readable(StoredValue::Present(7), "refused"), Ok(Some(7)));
    let malformed = StoredValue::<u8>::Malformed;
    assert_eq!(readable(malformed, "refused"), Err("refused"));
}
