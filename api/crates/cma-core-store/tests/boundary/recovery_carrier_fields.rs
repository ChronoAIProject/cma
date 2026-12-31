use cma_core_store::agent_capacity_recovery::carrier_fields::recovery_carrier_fields_match;
use mongodb::bson::doc;

#[test]
fn carrier_fields_refuse_missing_and_unknown_keys() {
    let required = ["work", "result"];
    let optional = ["lease"];
    for (row, fits) in [
        (doc! {"work": {}, "result": {}}, true),
        (doc! {"lease": null, "result": {}, "work": {}}, true),
        (doc! {"work": {}, "result": {}, "extension": true}, false),
        (doc! {"work": {}, "lease": null}, false),
        (doc! {"work": {}, "Result": {}}, false),
        (doc! {}, false),
    ] {
        let fields: Vec<_> = row.keys().map(String::as_str).collect();
        assert_eq!(
            recovery_carrier_fields_match(&fields, &required, &optional),
            fits
        );
    }
}
