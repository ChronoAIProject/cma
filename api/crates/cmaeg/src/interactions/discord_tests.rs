use serde_json::json;

#[test]
fn historical_click_serialization_is_unchanged_and_empty_selection_is_explicit() {
    let historical = r#"{"event_id":"event","callback_id":"callback","action":0,"occurred_at":"2026-10-27T00:00:00Z"}"#;
    let mut click: super::card::Click = serde_json::from_str(historical).unwrap();
    assert_eq!(serde_json::to_string(&click).unwrap(), historical);
    click.selection = Some(vec![]);
    assert_eq!(
        serde_json::to_value(&click).unwrap()["selection"],
        json!([])
    );
}
