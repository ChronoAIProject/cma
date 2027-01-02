use super::*;

#[test]
fn measured_delivery_keeps_typed_keys_and_identity() {
    let stream = "11111111-1111-4111-8111-111111111111";
    let source = "22222222-2222-4222-8222-222222222222";
    assert_eq!(delivery_document("a/b", stream, source), doc! {
        "_id": {"measured_usage_v1": "delivery/612f62/11111111-1111-4111-8111-111111111111"},
        "document_schema_version":1_i64,
        "stream_id":"11111111-1111-4111-8111-111111111111",
        "source_stream":"22222222-2222-4222-8222-222222222222",
    });
    assert_eq!(delivery_cursor(""), None);
    assert_eq!(delivery_cursor(source), Some(source));
    assert!(measured_delivery_fields(Some(1), stream, source));
    assert!(!measured_delivery_fields(Some(0), stream, source));
    assert!(!measured_delivery_fields(Some(1), stream, "invalid"));
    assert!(measured_delivery_key(
        "delivery/612f62/11111111-1111-4111-8111-111111111111", "delivery/612f62/", stream,
    ));
    assert!(!measured_delivery_key(
        "delivery/612f62/11111111-1111-4111-8111-111111111111", "delivery/612f62/", source,
    ));
    assert!(measured_delivery_stream(stream, stream));
    assert!(!measured_delivery_stream(stream, source));
}
