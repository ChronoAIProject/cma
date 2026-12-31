//! The decisions of a skill claim. The transaction that holds the session stays with its caller.
use mongodb::bson::Bson;

pub mod rules;

impl From<Option<&Bson>> for rules::StoredShard {
    // formal: blocked — Name the type of the stored shard number and copy the number. | BSON value | The verifier does not see the value; the test stores every BSON type. | skill_claim::each_stored_type_is_read_as_its_shard
    fn from(value: Option<&Bson>) -> Self {
        match value {
            Some(Bson::Int32(number)) => Self::Int32(*number),
            Some(Bson::Int64(number)) => Self::Int64(*number),
            _ => Self::Other,
        }
    }
}
