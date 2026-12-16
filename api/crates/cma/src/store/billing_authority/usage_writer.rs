//! Allocated evidence promotion shares the existing billing reader barrier.
use super::*;
use mongodb::ClientSession;

pub(in crate::store) const PREPARED_ID: &str = "allocated-usage-writer-v1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::store) enum Writer {
    Legacy,
    Prepared,
    V2 { destination: String },
}

pub(in crate::store) fn preparation() -> Document {
    doc! {"_id":PREPARED_ID, "document_schema_version":1_i64, "allocated_writer_version":1_i64}
}

pub(in crate::store) fn decode(rows: &mut Vec<Document>) -> Result<Writer, StoreError> {
    let prepared = rows
        .iter()
        .position(|row| row.get_str("_id").ok() == Some(PREPARED_ID))
        .map(|index| rows.remove(index));
    if prepared.as_ref().is_some_and(|row| row != &preparation()) {
        return Err(malformed());
    }
    let Some(floor) = rows
        .iter_mut()
        .find(|row| row.get_str("_id").ok() == Some(format_v1::FLOOR_ID))
    else {
        return if prepared.is_none() {
            Ok(Writer::Legacy)
        } else {
            Err(malformed())
        };
    };
    if floor.get_i64("minimum_reader").ok() != Some(2) {
        return Ok(if prepared.is_some() {
            Writer::Prepared
        } else {
            Writer::Legacy
        });
    }
    if prepared.is_none() || floor.remove("allocated_writer_version") != Some(2_i64.into()) {
        return Err(malformed());
    }
    let digest = |value: &str| {
        value.len() == 64
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    };
    let destination = floor
        .remove("usage_destination")
        .and_then(|v| match v {
            mongodb::bson::Bson::String(value) if digest(&value) => Some(value),
            _ => None,
        })
        .ok_or_else(malformed)?;
    if !matches!(floor.remove("reader_proof_sha256"), Some(mongodb::bson::Bson::String(value)) if digest(&value))
    {
        return Err(malformed());
    }
    // The old decoder still sees reader 2 and refuses this row at startup.
    floor.insert("minimum_reader", 1_i64);
    Ok(Writer::V2 { destination })
}

pub(in crate::store) async fn promote(
    database: &Database,
    session: &mut ClientSession,
    destination: &str,
    proof_digest: &str,
) -> Result<(), StoreError> {
    let rows = super::super::durability::majority_collection::<Document>(
        database,
        super::super::settings::SETTINGS,
    );
    let [floor, state] = format_v1::proposed_documents();
    let current = rows
        .find_one(doc! {"_id":format_v1::STATE_ID})
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    let prepared = rows
        .find_one(doc! {"_id":PREPARED_ID})
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    if current.as_ref() != Some(&state) || prepared.as_ref() != Some(&preparation()) {
        return Err(malformed());
    }
    let updated = rows
        .update_one(
            floor,
            doc! {"$set":{
                "minimum_reader":2_i64,"allocated_writer_version":2_i64,
                "usage_destination":destination,"reader_proof_sha256":proof_digest,
            }},
        )
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    if updated.matched_count != 1 {
        return Err(malformed());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_barrier_refuses_the_promoted_floor() {
        let [mut floor, state] = format_v1::proposed_documents();
        floor.insert("minimum_reader", 2_i64);
        floor.insert("allocated_writer_version", 2_i64);
        floor.insert("usage_destination", "a".repeat(64));
        floor.insert("reader_proof_sha256", "b".repeat(64));
        assert!(format_v1::decode_pair(vec![floor.clone(), state.clone()]).is_err());
        let mut rows = vec![floor, state, preparation()];
        assert_eq!(
            decode(&mut rows).unwrap(),
            Writer::V2 {
                destination: "a".repeat(64)
            }
        );
        assert!(format_v1::decode_pair(rows)
            .unwrap()
            .require_legacy_compatible()
            .is_ok());
    }

    #[test]
    fn missing_preparation_cannot_authorize_version_two() {
        let [mut floor, state] = format_v1::proposed_documents();
        floor.insert("minimum_reader", 2_i64);
        assert!(decode(&mut vec![floor, state]).is_err());
        assert_eq!(decode(&mut vec![]).unwrap(), Writer::Legacy);
    }
}
