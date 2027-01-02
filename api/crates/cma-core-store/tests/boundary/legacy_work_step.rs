use cma_core_store::work_schema::strip_historical_sandbox_work_step;
use mongodb::bson::{doc, Bson};

#[test]
fn historical_work_step_strips_only_the_original_shapes() {
    for step in [
        doc! { "kind": "activate" },
        doc! { "kind": "create_profile_workspace", "index": 0_i32 },
        doc! { "kind": "create_profile_workspace", "index": 65_535_i64 },
    ] {
        let mut record = doc! { "lifecycle": {}, "work": { "step": step, "attempts": 4_i64 } };
        assert_eq!(strip_historical_sandbox_work_step(&mut record), Ok(()));
        assert_eq!(
            record,
            doc! { "lifecycle": {}, "work": {"attempts": 4_i64} }
        );
    }

    for step in [
        Bson::String("activate".into()),
        Bson::Document(doc! { "kind": "unknown" }),
        Bson::Document(doc! { "kind": "activate", "index": 0_i32 }),
        Bson::Document(doc! { "kind": "create_profile_workspace", "index": 65_536_i64 }),
        Bson::Document(doc! { "kind": "create_profile_workspace", "index": -1_i32 }),
        Bson::Document(doc! { "kind": "create_profile_workspace", "index": 1.0 }),
    ] {
        let mut record = doc! { "lifecycle": {}, "work": { "step": step } };
        assert_eq!(
            strip_historical_sandbox_work_step(&mut record),
            Err("invalid historical sandbox work step".into())
        );
        assert_eq!(record, doc! { "lifecycle": {}, "work": {} });
    }
    let original = doc! { "work": { "step": {"kind": "activate"} } };
    let mut other = original.clone();
    assert_eq!(strip_historical_sandbox_work_step(&mut other), Ok(()));
    assert_eq!(other, original);
    let mut wrong_lifecycle_type =
        doc! { "lifecycle": false, "work": { "step": {"kind": "activate"} } };
    let original = wrong_lifecycle_type.clone();
    assert_eq!(
        strip_historical_sandbox_work_step(&mut wrong_lifecycle_type),
        Err("invalid historical sandbox work step".into())
    );
    assert_eq!(wrong_lifecycle_type, original);
}

#[test]
fn historical_work_step_refuses_corrupt_lifecycle_and_work_documents() {
    let no_lifecycle = doc! { "work": { "step": { "kind": "activate" }, "attempts": 4_i64 } };
    let no_work = doc! { "lifecycle": {} };
    let no_step = doc! { "lifecycle": {}, "work": { "attempts": 4_i64 } };
    for original in [no_lifecycle, no_work, no_step, doc! { "work": false }] {
        let mut actual = original.clone();
        assert_eq!(strip_historical_sandbox_work_step(&mut actual), Ok(()));
        assert_eq!(actual, original);
    }
    for invalid in [
        Bson::Null,
        Bson::Int64(7),
        Bson::Boolean(false),
        Bson::String("foreign".into()),
        Bson::Array(vec![]),
    ] {
        let malformed_lifecycle =
            doc! { "lifecycle": invalid.clone(), "work": { "step": { "kind": "activate" } } };
        let malformed_work = doc! { "lifecycle": {}, "work": invalid };
        for original in [malformed_lifecycle, malformed_work] {
            let mut actual = original.clone();
            assert_eq!(
                strip_historical_sandbox_work_step(&mut actual),
                Err("invalid historical sandbox work step".into())
            );
            assert_eq!(actual, original);
        }
    }
    let mut valid =
        doc! { "lifecycle": {}, "work": { "step": { "kind": "activate" }, "attempts": 4_i64 } };
    assert_eq!(strip_historical_sandbox_work_step(&mut valid), Ok(()));
    assert_eq!(
        valid,
        doc! { "lifecycle": {}, "work": { "attempts": 4_i64 } }
    );
}
