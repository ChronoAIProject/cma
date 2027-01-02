use cma_core_store::work_schema::normalize_checkpoint_capture;
use mongodb::bson::{doc, Bson, Document};
use sha2::{Digest, Sha256};

#[test]
fn historical_capture_requires_exact_authority() {
    let operation = "sandbox-lifecycle-v1:sandbox:3";
    let capture_id = format!("{:x}", Sha256::digest(b"sandbox-lifecycle-v1:sandbox:3:writer-hold:2"));
    let authority = doc! {
        "operation_id": operation, "generation": 3_i32, "requested_at": "retained time",
        "writer_resume_token": &capture_id, "writer_resume_generation": 2_i64,
    };
    let record = |capture: Document| {
        doc! {
            "id": "sandbox", "lifecycle": {"next_authority": 4_i64, "checkpoint_capture": capture},
        }
    };
    let mut exact = record(doc! {"authority": authority.clone(), "other": true});
    assert_eq!(normalize_checkpoint_capture(&mut exact), Ok(()));
    assert_eq!(
        exact,
        record(doc! {"other": true, "capture_id": &capture_id, "started_at": "retained time"})
    );
    for (field, value) in [
        ("writer_resume_generation", Bson::Null),
        ("generation", Bson::Int64(-1)),
        ("generation", Bson::Int32(4)),
        ("writer_resume_token", Bson::String("different".into())),
        ("operation_id", Bson::String("different".into())),
        ("extra", Bson::Boolean(true)),
    ] {
        let mut corrupt = authority.clone();
        corrupt.insert(field, value);
        let mut refused = record(doc! {"authority": corrupt});
        assert_eq!(
            normalize_checkpoint_capture(&mut refused),
            Err("invalid historical checkpoint capture authority".into())
        );
        assert_eq!(refused, record(doc! {}));
    }
    let mut collision = record(doc! {"authority": authority, "started_at": Bson::Null});
    assert!(normalize_checkpoint_capture(&mut collision).is_err());
    assert_eq!(collision, record(doc! {"started_at": Bson::Null}));
}

#[test]
fn checkpoint_capture_distinguishes_absence_from_malformed_documents() {
    for original in [
        doc! { "id": "sandbox" },
        doc! { "id": "sandbox", "lifecycle": {} },
        doc! { "id": "sandbox", "lifecycle": { "next_authority": 4_i64, "checkpoint_capture": Bson::Null } },
        doc! { "id": "sandbox", "lifecycle": { "checkpoint_capture": {"capture_id": "already-normalized", "started_at": "retained stamp"} } },
    ] {
        let mut actual = original.clone();
        assert_eq!(normalize_checkpoint_capture(&mut actual), Ok(()));
        assert_eq!(actual, original);
    }
    for invalid in [
        Bson::Null,
        Bson::Boolean(false),
        Bson::String("foreign".into()),
        Bson::Array(vec![]),
    ] {
        let original = doc! { "id": "sandbox", "lifecycle": invalid };
        let mut actual = original.clone();
        assert_eq!(
            normalize_checkpoint_capture(&mut actual),
            Err("invalid historical checkpoint capture authority".into())
        );
        assert_eq!(actual, original);
    }
    for invalid in [
        Bson::Int64(7),
        Bson::Boolean(false),
        Bson::String("foreign".into()),
        Bson::Array(vec![]),
    ] {
        let original = doc! { "id": "sandbox", "lifecycle": { "next_authority": 4_i64, "checkpoint_capture": invalid } };
        let mut actual = original.clone();
        assert_eq!(
            normalize_checkpoint_capture(&mut actual),
            Err("invalid historical checkpoint capture authority".into())
        );
        assert_eq!(actual, original);
    }
}
