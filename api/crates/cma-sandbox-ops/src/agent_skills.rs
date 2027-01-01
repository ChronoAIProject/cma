//! Immutable skill selection and material validation for Agent operations.
use layer2_core::profiles::{SkillRef, SkillSource};
use layer2_core::sandbox::{ResolvedAgentSkill, Sandbox};
use layer3_adapter::AgentSkill;

use crate::skill_rules::{self, SkillRequest};

pub mod authority;
pub mod authority_rules;
pub mod http;
pub mod http_rules;
pub mod response;
pub mod response_rules;
pub mod transport;

const ORNN_PROXY_PATH: &[&str] = &["api", "v1", "proxy", "s", "ornn-api"];
const ORNN_SKILLS_PATH: &[&str] = &["api", "v1", "skills"];
pub const MAX_REFERENCES: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AgentSkillResolutionError {
    #[error("skill source is temporarily unavailable: {0}")]
    Unavailable(String),
    #[error("skill reference is unavailable: {0}")]
    NotFound(String),
    #[error("skill source returned invalid material: {0}")]
    Invalid(String),
}

/// Resolves profile references to immutable archives before home materialization.
#[async_trait::async_trait]
pub trait AgentSkillResolver: Send + Sync {
    // formal: blocked — The async trait default calls skill_rules::default_warm_skill_call on the original length and constructs its selected typed result | skill::default_warm_skill_call_rule
    async fn resolve_warm(
        &self,
        _owner: &layer2_core::SubjectId,
        references: &[SkillRef],
    ) -> Result<Vec<ResolvedAgentSkill>, AgentSkillResolutionError> {
        skill_rules::default_warm_skill_call(references.len())
            .map(|()| Vec::new())
            .map_err(unavailable)
    }

    // formal: blocked — The async trait default calls skill_rules::default_warm_skill_call on the original length and constructs its selected typed result | skill::default_warm_skill_call_rule
    async fn warm_archives(
        &self,
        _owner: &layer2_core::SubjectId,
        material: &[ResolvedAgentSkill],
    ) -> Result<Vec<layer3_adapter::SkillArchive>, AgentSkillResolutionError> {
        skill_rules::default_warm_skill_call(material.len())
            .map(|()| Vec::new())
            .map_err(unavailable)
    }

    async fn resolve(
        &self,
        sandbox: &Sandbox,
        references: &[SkillRef],
    ) -> Result<Vec<ResolvedAgentSkill>, AgentSkillResolutionError>;

    fn runtime_skills(
        &self,
        material: &[ResolvedAgentSkill],
    ) -> Result<Vec<AgentSkill>, AgentSkillResolutionError>;
}

// formal: core — Project source and version bytes, then format the selected refusal or return the unchanged version | skill_rules::skill_request
pub fn requested_version(
    reference: &SkillRef,
    index: usize,
) -> Result<Option<&str>, AgentSkillResolutionError> {
    let version = reference.version.as_deref();
    let result = skill_rules::skill_request(
        matches!(reference.source, SkillSource::Ornn),
        reference.id.as_str().as_bytes(),
        version.map(str::as_bytes),
    );
    requested_version_outcome(result, version, index)
}

// formal: core — Map the checked skill request result and retain the exact admitted version | skill_rules::skill_request
fn requested_version_outcome(
    result: SkillRequest,
    version: Option<&str>,
    index: usize,
) -> Result<Option<&str>, AgentSkillResolutionError> {
    match result {
        SkillRequest::UnsupportedSource => Err(invalid(index, "skill source is unsupported")),
        SkillRequest::UnsafeId => Err(invalid(index, "Ornn skill id is not a safe runtime name")),
        SkillRequest::InvalidVersion => Err(invalid(
            index,
            "Ornn skill version is neither a literal release nor a supported dist-tag",
        )),
        SkillRequest::Accepted => Ok(version),
        SkillRequest::Unpinned => Ok(None),
    }
}

// formal: core — Project the original ordered references, forwarding the checked first refusal | skill_rules::ornn_roster
pub fn admit_ornn_references(references: &[SkillRef]) -> Result<bool, AgentSkillResolutionError> {
    let outcome = if skill_rules::skill_limit(references.len()) {
        let rows = references.iter().map(ornn_reference).collect::<Vec<_>>();
        skill_rules::ornn_roster(&rows)
    } else {
        skill_rules::OrnnRoster::TooMany
    };
    match outcome {
        skill_rules::OrnnRoster::Empty => Ok(false),
        skill_rules::OrnnRoster::Admit => Ok(true),
        skill_rules::OrnnRoster::TooMany => Err(AgentSkillResolutionError::Invalid(format!(
            "a profile may reference at most {MAX_REFERENCES} skills"
        ))),
        skill_rules::OrnnRoster::Invalid(index, reason) => {
            requested_version_outcome(reason, None, index).map(|_| false)
        }
        skill_rules::OrnnRoster::Duplicate(index) => {
            Err(invalid(index, "skill id duplicates another home entry"))
        }
    }
}

// formal: no decision — Project the original source tag, bare ID and supplied version.
fn ornn_reference(reference: &SkillRef) -> skill_rules::OrnnReference<'_> {
    let SkillSource::Ornn = reference.source;
    skill_rules::OrnnReference {
        source_is_ornn: true,
        id: reference.id.as_str(),
        version: reference.version.as_deref().map(str::as_bytes),
    }
}

// formal: core — Keep material refusal first, then apply exact ordered request reconciliation | skill_rules::ornn_selection
pub fn validate_skill_selection(
    references: &[SkillRef],
    material: &[ResolvedAgentSkill],
) -> Result<(), AgentSkillResolutionError> {
    validate_material(material)?;
    let result = if skill_rules::skill_count(references.len(), material.len()) {
        let wanted = references.iter().map(ornn_reference).collect::<Vec<_>>();
        let got = material
            .iter()
            .map(|row| {
                let SkillSource::Ornn = row.source;
                skill_rules::SelectedOrnnSkill {
                    source_is_ornn: true,
                    id: row.id.as_str(),
                    release: row.version.as_str(),
                }
            })
            .collect::<Vec<_>>();
        skill_rules::ornn_selection(&wanted, &got)
    } else {
        skill_rules::OrnnSelection::CountChanged
    };
    match result {
        skill_rules::OrnnSelection::CountChanged => {
            Err(invalid(0, "skill selection changed the reference count"))
        }
        skill_rules::OrnnSelection::InvalidReference(index, problem) => {
            requested_version_outcome(problem, None, index).map(|_| ())
        }
        skill_rules::OrnnSelection::Changed(index) => Err(invalid(
            index,
            "skill selection changed the reference identity or literal pin",
        )),
        skill_rules::OrnnSelection::Admit => Ok(()),
    }
}

// formal: core — Pass the complete ordered persisted roster and retain the first invalid index | skill_rules::ornn_persisted_roster
pub fn validate_material(material: &[ResolvedAgentSkill]) -> Result<(), AgentSkillResolutionError> {
    let result = if skill_rules::skill_limit(material.len()) {
        let rows = material
            .iter()
            .map(|row| skill_rules::OrnnPersisted {
                source_is_ornn: matches!(row.source, SkillSource::Ornn),
                id: row.id.as_str(),
                name: row.name.as_deref(),
                release: row.version.as_str(),
                digest: row.archive_sha256.as_bytes(),
            })
            .collect::<Vec<_>>();
        skill_rules::ornn_persisted_roster(&rows)
    } else {
        skill_rules::OrnnPersistedRoster::TooMany
    };
    match result {
        skill_rules::OrnnPersistedRoster::TooMany => {
            Err(invalid(0, "skill selection exceeds the reference limit"))
        }
        skill_rules::OrnnPersistedRoster::Invalid(index) => {
            Err(invalid(index, "persisted skill selection is invalid"))
        }
        skill_rules::OrnnPersistedRoster::Admit => Ok(()),
    }
}

// formal: core — Project the runtime identifier's UTF-8 bytes | skill_rules::skill_id
pub fn safe_skill_id(id: &str) -> bool {
    skill_rules::skill_id(id.as_bytes())
}

// formal: core — Pass the original release bytes to the checked grammar | skill_rules::skill_release
pub fn canonical_ornn_version(version: &str) -> bool {
    skill_rules::skill_release(version.as_bytes())
}

// formal: core — Pass the original string to the proved name check | skill_rules::skill_name
pub fn safe_skill_name(name: &str) -> bool {
    skill_rules::skill_name(name)
}

// formal: core — Project digest string to exact lowercase hexadecimal bytes | rules::history_digest_valid
pub fn canonical_sha256(value: &str) -> bool {
    crate::rules::history_digest_valid(value.as_bytes())
}

#[expect(
    clippy::result_unit_err,
    reason = "The legacy resolver supplies the precise caller-specific locator refusal"
)]
// formal: blocked — URL library path and query encoding, canonical size and authority checks | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
pub fn skill_detail_url(
    origin: &reqwest::Url,
    id: &str,
    version: Option<&str>,
) -> Result<reqwest::Url, ()> {
    let mut url = skill_url(origin, id)?;
    if let Some(version) = version {
        url.query_pairs_mut().append_pair("version", version);
    }
    valid_url(&url).then_some(url).ok_or(())
}

#[expect(
    clippy::result_unit_err,
    reason = "The legacy resolver supplies the precise caller-specific locator refusal"
)]
// formal: blocked — URL library immutable release path construction and validation | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
pub fn skill_download_url(
    origin: &reqwest::Url,
    id: &str,
    version: &str,
) -> Result<reqwest::Url, ()> {
    let mut url = skill_url(origin, id)?;
    url.path_segments_mut()
        .map_err(|_| ())?
        .extend(["versions", version, "download"]);
    valid_url(&url).then_some(url).ok_or(())
}

// formal: blocked — Validate safe identity then extend canonical library URL segments | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
fn skill_url(origin: &reqwest::Url, id: &str) -> Result<reqwest::Url, ()> {
    if !safe_skill_id(id) {
        return Err(());
    }
    let mut url = origin.clone();
    url.path_segments_mut()
        .map_err(|_| ())?
        .extend(ORNN_PROXY_PATH.iter().chain(ORNN_SKILLS_PATH).copied())
        .push(id);
    Ok(url)
}

// formal: core — Project the encoded URL's length, host, credentials and fragment | skill_rules::skill_url
fn valid_url(url: &reqwest::Url) -> bool {
    skill_rules::skill_url(
        url.as_str().len(),
        url.host_str().is_some(),
        url.username().is_empty(),
        url.password().is_none(),
        url.fragment().is_none(),
    )
}

// formal: core — Keep parser errors separate and qualify its canonical origin against the exact raw input | skill_rules::skill_origin
pub fn parse_platform_origin(raw: &str) -> Result<reqwest::Url, String> {
    let parsed = reqwest::Url::parse(raw)
        .map_err(|_| "agent skill platform origin is not a valid URL".to_string())?;
    let canonical = parsed.origin().ascii_serialization();
    if !skill_rules::skill_origin(
        raw.len(),
        raw,
        &canonical,
        parsed.scheme(),
        parsed.host_str().is_some(),
        parsed.username().is_empty(),
        parsed.password().is_none(),
        parsed.path(),
        parsed.query().is_none(),
        parsed.fragment().is_none(),
    ) {
        return Err("agent skill platform origin must be one canonical HTTPS origin".into());
    }
    Ok(parsed)
}

// formal: blocked — Allocate legacy unavailable error carrying supplied detail | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
pub fn unavailable(detail: &str) -> AgentSkillResolutionError {
    AgentSkillResolutionError::Unavailable(detail.into())
}

// formal: blocked — Format exact legacy reference index and invalid material error | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
pub fn invalid(index: usize, detail: &str) -> AgentSkillResolutionError {
    AgentSkillResolutionError::Invalid(format!("skill reference {index}: {detail}"))
}
