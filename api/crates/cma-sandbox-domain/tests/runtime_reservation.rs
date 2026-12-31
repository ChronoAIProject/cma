use cma_sandbox_domain::runtime_reservation::SandboxRuntimeProvisionReservation;
use serde_json::{from_value, json, to_value};

#[test]
fn provision_reservation_retains_exact_authority_fields() {
    let fields = json!({"operation_id": "reservation-1", "generation": 12});
    let record: SandboxRuntimeProvisionReservation = from_value(fields.clone()).unwrap();
    assert_eq!(record.operation_id, "reservation-1");
    assert_eq!(record.generation, 12);
    assert_eq!(to_value(record).unwrap(), fields);
    for refused in [
        json!({"operation_id": "reservation-1"}),
        json!({"operation_id": "reservation-1", "generation": -1}),
        json!({"operation_id": "reservation-1", "generation": 12, "other": true}),
    ] {
        assert!(from_value::<SandboxRuntimeProvisionReservation>(refused).is_err());
    }
}
