use cma_sandbox_domain::event::{dated_event, Event, EventKind, PressureDimension};
use cma_types::CoreError;
use serde_json::json;

#[test]
fn event_constructor_requires_exact_identity() {
    let error =
        CoreError::InvalidRequest("an event requires a resource id and positive sequence".into());
    for (id, sequence) in [("", 1), (" \t\u{2003}", 1), ("sandbox", 0)] {
        assert_eq!(
            Event::new(id, sequence, EventKind::Deleted),
            Err(error.clone())
        );
    }
    let event = Event::new(" sandbox ", u64::MAX, EventKind::Created).unwrap();
    assert_eq!(event.resource_id, " sandbox ");
    assert_eq!(event.sequence, u64::MAX);
    assert!(cma_types::seconds_from_rfc3339(&event.at).is_some());
}

#[test]
fn event_uses_the_original_envelope_fields() {
    let event = dated_event(
        " sandbox ".into(),
        2,
        "2026-01-02T03:04:05Z".into(),
        EventKind::PressureClosed {
            dimension: PressureDimension::Memory,
            peak_permille: 800,
            duration_seconds: 17,
        },
    );
    let wire = json!({
        "resource_id": " sandbox ",
        "sequence": 2,
        "at": "2026-01-02T03:04:05Z",
        "kind": {"type": "pressure_closed", "dimension": "memory", "peak_permille": 800, "duration_seconds": 17},
    });
    assert_eq!(serde_json::to_value(&event).unwrap(), wire);
    assert_eq!(serde_json::from_value::<Event>(wire).unwrap(), event);
}
