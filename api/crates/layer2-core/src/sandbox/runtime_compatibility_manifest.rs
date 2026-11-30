use std::collections::{BTreeSet, HashMap, HashSet};
use std::num::NonZeroU32;

use semver::Version;
use serde::{Deserialize, Deserializer};

use super::{
    valid_runtime_image, CompatibilityRequest, QualificationTarget, RuntimeCapability, BASELINE,
};
use crate::released_runtime::ReleasedLane;

const SCHEMA: &str = "cma-runtime-compatibility-v1";
const MAX_MANIFEST_BYTES: usize = 256 * 1024;

/// Evidence for one exact AM/EG qualification target. The release composition
/// supplies the artifact only after verifying its authenticity and provenance.
#[derive(Debug)]
pub struct CompatibilityManifest {
    target: TargetImages,
    lanes: HashMap<ReleasedLane, Lane>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CompatibilityManifestError {
    #[error("runtime qualification manifest exceeds its size limit")]
    Oversized,
    #[error("runtime qualification manifest has an invalid format")]
    InvalidFormat,
    #[error("runtime qualification manifest uses an unsupported schema")]
    UnsupportedSchema,
    #[error("runtime qualification manifest contains invalid or ambiguous evidence")]
    InvalidEvidence,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestDocument {
    schema: String,
    target: TargetImages,
    lanes: Vec<LaneDocument>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TargetImages {
    agent_manager: String,
    event_gateway: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LaneDocument {
    lane: ReleasedLane,
    epoch: NonZeroU32,
    #[serde(deserialize_with = "parse_release")]
    minimum_release: Version,
    images: Vec<ImageDocument>,
    revoked: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImageDocument {
    image: String,
    #[serde(deserialize_with = "parse_release")]
    release: Version,
    capabilities: BTreeSet<RuntimeCapability>,
}

#[derive(Debug)]
pub(super) struct Lane {
    epoch: NonZeroU32,
    pub(super) minimum_release: Version,
    pub(super) images: HashMap<String, CertifiedImage>,
    pub(super) revoked: HashSet<String>,
}

#[derive(Debug)]
pub(super) struct CertifiedImage {
    pub(super) release: Version,
    pub(super) capabilities: BTreeSet<RuntimeCapability>,
}

impl CertifiedImage {
    pub(super) fn has_baseline(&self) -> bool {
        BASELINE
            .iter()
            .all(|capability| self.capabilities.contains(capability))
    }
}

impl CompatibilityManifest {
    /// Parse an artifact obtained through the trusted release channel. This
    /// validates the evidence shape and its internal consistency.
    pub fn from_verified_json(bytes: &[u8]) -> Result<Self, CompatibilityManifestError> {
        use CompatibilityManifestError as Error;
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Err(Error::Oversized);
        }
        let manifest: ManifestDocument =
            serde_json::from_slice(bytes).map_err(|_| Error::InvalidFormat)?;
        if manifest.schema != SCHEMA {
            return Err(Error::UnsupportedSchema);
        }
        if !valid_runtime_image(&manifest.target.agent_manager)
            || !valid_runtime_image(&manifest.target.event_gateway)
            || manifest.target.agent_manager == manifest.target.event_gateway
            || manifest.lanes.is_empty()
        {
            return Err(Error::InvalidEvidence);
        }
        let mut lanes = HashMap::new();
        for lane in manifest.lanes {
            let key = lane.lane;
            if lanes.insert(key, Lane::try_from(lane)?).is_some() {
                return Err(Error::InvalidEvidence);
            }
        }
        Ok(Self {
            target: manifest.target,
            lanes,
        })
    }

    pub(super) fn lane(&self, request: &CompatibilityRequest<'_>) -> Option<&Lane> {
        let target = QualificationTarget {
            agent_manager: &self.target.agent_manager,
            event_gateway: &self.target.event_gateway,
        };
        self.lanes
            .get(&request.lane)
            .filter(|lane| target == request.target && lane.epoch == request.epoch)
    }
}

impl TryFrom<LaneDocument> for Lane {
    type Error = CompatibilityManifestError;

    fn try_from(lane: LaneDocument) -> Result<Self, Self::Error> {
        use CompatibilityManifestError as Error;
        let mut images = HashMap::new();
        for image in lane.images {
            if !valid_runtime_image(&image.image) {
                return Err(Error::InvalidEvidence);
            }
            let evidence = CertifiedImage {
                release: image.release,
                capabilities: image.capabilities,
            };
            if images.insert(image.image, evidence).is_some() {
                return Err(Error::InvalidEvidence);
            }
        }
        if !images
            .values()
            .any(|image| image.release == lane.minimum_release && image.has_baseline())
        {
            return Err(Error::InvalidEvidence);
        }
        let mut revoked = HashSet::new();
        for image in lane.revoked {
            if !valid_runtime_image(&image) || !revoked.insert(image) {
                return Err(Error::InvalidEvidence);
            }
        }
        Ok(Self {
            epoch: lane.epoch,
            minimum_release: lane.minimum_release,
            images,
            revoked,
        })
    }
}

fn parse_release<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Version, D::Error> {
    let release = String::deserialize(deserializer)?;
    Version::parse(&release).map_err(|_| serde::de::Error::custom("invalid Runtime release"))
}
