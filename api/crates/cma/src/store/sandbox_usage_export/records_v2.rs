use super::{
    records::{decode, decode_record, hash, Captured},
    *,
};
use layer2_core::sandbox::SandboxStatus;
use mongodb::bson::Bson;

const PRIOR_STATUS: &str = "prior_lifecycle_state";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Version {
    V1,
    V2(Option<SandboxStatus>),
}

impl Version {
    pub(super) fn number(self) -> i64 {
        match self {
            Self::V1 => 1,
            Self::V2(_) => 2,
        }
    }

    pub(super) fn digest(self, capture: &Captured) -> Result<String, SandboxStoreError> {
        let bytes = match self {
            Self::V1 => serde_json::to_vec(capture),
            Self::V2(prior) => serde_json::to_vec(&(2, capture, prior)),
        }
        .map_err(|_| corrupt())?;
        Ok(hash(&bytes))
    }

    pub(super) fn write_prior(self, row: &mut Document) {
        if let Self::V2(prior) = self {
            row.insert(
                PRIOR_STATUS,
                prior.map(|s| s.as_str().into()).unwrap_or(Bson::Null),
            );
        }
    }

    pub(super) fn read(row: &Document) -> Result<(Captured, Self), SandboxStoreError> {
        match row.get_i64("document_schema_version").ok() {
            Some(1) if !row.contains_key(PRIOR_STATUS) => Ok((decode(row)?, Self::V1)),
            Some(2) => {
                let capture: Captured = decode_record(row)?;
                let prior: Option<SandboxStatus> = mongodb::bson::deserialize_from_bson(
                    row.get(PRIOR_STATUS).cloned().ok_or_else(corrupt)?,
                )
                .map_err(|_| corrupt())?;
                if capture.source.started_at < capture.source.ended_at && prior.is_none() {
                    return Err(corrupt());
                }
                Ok((capture, Self::V2(prior)))
            }
            _ => Err(corrupt()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::sandbox_usage_export::fixture_tests::golden_capture;

    fn row(version: Version, capture: &Captured) -> Document {
        let mut row = doc! {
            "_id":capture.source.transaction_id(),
            "document_schema_version":version.number(),
            "stream_id":&capture.stream_id,
            "sandbox_id":capture.source.sandbox_id.as_str(),
            "owner":capture.source.owner.as_str(),
            "revision":capture.source.revision as i64,
            "source_digest":version.digest(capture).unwrap(),
            "record":super::super::records::encode(capture).unwrap(),
        };
        version.write_prior(&mut row);
        row
    }

    #[test]
    fn prior_state_is_required_and_bound_to_the_v2_digest() {
        let (_, capture) = golden_capture();
        let prior = Version::V2(Some(SandboxStatus::Active));
        let original = row(prior, &capture);
        assert_eq!(Version::read(&original).unwrap(), (capture.clone(), prior));
        assert!(super::super::project::read_capture(&original).is_ok());
        for value in [Bson::Null, "unknown".into(), "paused".into()] {
            let mut damaged = original.clone();
            damaged.insert(PRIOR_STATUS, value);
            assert!(super::super::project::read_capture(&damaged).is_err());
        }
        let mut missing = original.clone();
        missing.remove(PRIOR_STATUS);
        assert!(Version::read(&missing).is_err());
        let legacy = row(Version::V1, &capture);
        assert_eq!(Version::read(&legacy).unwrap(), (capture, Version::V1));
        let mut unexpected = legacy;
        unexpected.insert(PRIOR_STATUS, Bson::Null);
        assert!(Version::read(&unexpected).is_err());
    }
}
