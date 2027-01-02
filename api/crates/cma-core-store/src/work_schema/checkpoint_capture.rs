//! Translate checkpoint authority stored by the predecessor at the database read boundary.

use crate::stored_value::{document, readable, StoredNull};
use mongodb::bson::{Bson, Document};

pub mod rules;

// formal: core — Check the persisted authority fields in their original read order before updating the temporary BSON record. | BSON Document | Reject malformed lifecycle or checkpoint documents before obtaining a mutable borrow. Also decided by stored_value::rules::readable and work_schema::checkpoint_capture::rules::retained_checkpoint_generation. | work_schema::checkpoint_capture::rules::checkpoint_capture_source
pub fn normalize_checkpoint_capture(record: &mut Document) -> Result<(), String> {
    use sha2::{Digest, Sha256};

    let invalid = || "invalid historical checkpoint capture authority".to_owned();
    let sandbox_id = record.get_str("id").map(str::to_owned);
    let lifecycle = readable(
        document(record.get("lifecycle"), StoredNull::IsMalformed),
        "invalid historical checkpoint capture authority",
    )?;
    let observed = lifecycle.map(|lifecycle| {
        let next_authority = lifecycle.get("next_authority").and_then(checkpoint_number);
        let capture = document(lifecycle.get("checkpoint_capture"), StoredNull::IsAbsent);
        (next_authority, capture)
    });
    let Some((next_authority, _)) = rules::checkpoint_capture_source(observed)? else {
        return Ok(());
    };
    let capture = record
        .get_document_mut("lifecycle")
        .map_err(|_| invalid())?
        .get_document_mut("checkpoint_capture")
        .map_err(|_| invalid())?;
    let Some(authority) = capture.remove("authority") else {
        return Ok(());
    };
    if rules::checkpoint_field_collision(
        capture.contains_key("capture_id"),
        capture.contains_key("started_at"),
    ) {
        return Err(invalid());
    }
    let authority = authority.as_document().ok_or_else(invalid)?;
    let keys: Vec<_> = authority.keys().map(String::as_str).collect();
    if !rules::historical_checkpoint_keys(&keys) {
        return Err(invalid());
    }
    let sandbox_id = sandbox_id.map_err(|_| invalid())?;
    let operation_id = authority.get_str("operation_id").map_err(|_| invalid())?;
    let generation = rules::retained_checkpoint_generation(
        authority.get("generation").and_then(checkpoint_number),
        next_authority,
    )
    .ok_or_else(invalid)?;
    if !rules::checkpoint_identity_matches(
        operation_id,
        &format!("sandbox-lifecycle-v1:{sandbox_id}:{generation}"),
    ) {
        return Err(invalid());
    }
    let resume_generation = rules::checkpoint_resume_generation(
        authority
            .get("writer_resume_generation")
            .map(checkpoint_number),
    )
    .ok_or_else(invalid)?;
    let identity = if rules::checkpoint_has_writer_hold(resume_generation) {
        format!("{operation_id}:writer-hold:{resume_generation}")
    } else {
        operation_id.to_owned()
    };
    let capture_id = format!("{:x}", Sha256::digest(identity.as_bytes()));
    let retained_token = authority
        .get_str("writer_resume_token")
        .map_err(|_| invalid())?;
    if !rules::checkpoint_identity_matches(retained_token, &capture_id) {
        return Err(invalid());
    }
    let started_at = authority.get_str("requested_at").map_err(|_| invalid())?;
    capture.insert("capture_id", capture_id);
    capture.insert("started_at", started_at);
    Ok(())
}

// formal: core — Read the two signed BSON integer variants and pass the width-preserving value to the numeric rule. | work_schema::checkpoint_capture::rules::checkpoint_number_from_signed
fn checkpoint_number(value: &Bson) -> Option<u64> {
    let observed = match value {
        Bson::Int32(value) => Some(i64::from(*value)),
        Bson::Int64(value) => Some(*value),
        _ => None,
    };
    rules::checkpoint_number_from_signed(observed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::doc;

    #[test]
    fn historical_checkpoint_capture_preserves_the_verified_writer_release_identity() {
        use sha2::{Digest, Sha256};
        let operation_id = "sandbox-lifecycle-v1:sbx_capture:3";
        let token = format!("{:x}", Sha256::digest(operation_id.as_bytes()));
        let mut record = doc! {"id": "sbx_capture"};
        record.insert(
            "lifecycle",
            doc! {
                "next_authority": 4_i64,
                "checkpoint_capture": { "authority": {
                    "operation_id": operation_id,
                    "generation": 3_i64,
                    "requested_at": "2026-09-05T00:30:00Z",
                    "writer_resume_token": &token,
                } }
            },
        );
        let mut translated = record.clone();
        normalize_checkpoint_capture(&mut translated).unwrap();
        let capture = translated
            .get_document("lifecycle")
            .unwrap()
            .get_document("checkpoint_capture")
            .unwrap();
        assert_eq!(capture.get_str("capture_id").unwrap(), token);
        assert_eq!(
            capture.get_str("started_at").unwrap(),
            "2026-09-05T00:30:00Z"
        );
        assert!(!capture.contains_key("authority"));
        record
            .get_document_mut("lifecycle")
            .unwrap()
            .get_document_mut("checkpoint_capture")
            .unwrap()
            .get_document_mut("authority")
            .unwrap()
            .insert("writer_resume_token", "forged");
        assert!(normalize_checkpoint_capture(&mut record).is_err());
    }
}
