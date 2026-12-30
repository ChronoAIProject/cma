//! Immutable skill selection and material validation for Agent operations.
use layer2_core::profiles::{SkillRef, SkillSource};
use layer2_core::sandbox::{ResolvedAgentSkill, Sandbox};
use layer3_adapter::AgentSkill;

const ORNN_PROXY_PATH: &[&str] = &["api", "v1", "proxy", "s", "ornn-api"];
const ORNN_SKILLS_PATH: &[&str] = &["api", "v1", "skills"];
pub const MAX_REFERENCES: usize = 32;
const MAX_URL_BYTES: usize = 2_048;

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
    // formal: blocked — Async default port admits only empty legacy skill references | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
    async fn resolve_warm(
        &self,
        _owner: &layer2_core::SubjectId,
        references: &[SkillRef],
    ) -> Result<Vec<ResolvedAgentSkill>, AgentSkillResolutionError> {
        if references.is_empty() {
            Ok(Vec::new())
        } else {
            Err(unavailable("public warm skill source is not composed"))
        }
    }

    // formal: blocked — Async default port admits only empty legacy skill material | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
    async fn warm_archives(
        &self,
        _owner: &layer2_core::SubjectId,
        material: &[ResolvedAgentSkill],
    ) -> Result<Vec<layer3_adapter::SkillArchive>, AgentSkillResolutionError> {
        if material.is_empty() {
            Ok(Vec::new())
        } else {
            Err(unavailable("public warm skill source is not composed"))
        }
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

// formal: blocked — Legacy source and safe ID qualification; String slice parsing and version/tag classification | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
pub fn requested_version(
    reference: &SkillRef,
    index: usize,
) -> Result<Option<&str>, AgentSkillResolutionError> {
    if !matches!(reference.source, SkillSource::Ornn) {
        return Err(invalid(index, "skill source is unsupported"));
    }
    if !safe_skill_id(reference.id.as_str()) {
        return Err(invalid(index, "Ornn skill id is not a safe runtime name"));
    }
    let Some(version) = reference
        .version
        .as_deref()
        .filter(|version| !version.is_empty())
    else {
        return Ok(None);
    };
    let tag = version.strip_prefix('@').is_some_and(|tag| {
        !tag.is_empty()
            && tag.len() <= 50
            && tag.as_bytes()[0].is_ascii_lowercase()
            && tag
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    });
    if !canonical_ornn_version(version) && !tag {
        return Err(invalid(
            index,
            "Ornn skill version is neither a literal release nor a supported dist-tag",
        ));
    }
    Ok(Some(version))
}

// formal: blocked — Exact order, count, identity and pinned version of legacy material | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
pub fn validate_skill_selection(
    references: &[SkillRef],
    material: &[ResolvedAgentSkill],
) -> Result<(), AgentSkillResolutionError> {
    validate_material(material)?;
    if references.len() != material.len() {
        return Err(invalid(0, "skill selection changed the reference count"));
    }
    for (index, (reference, skill)) in references.iter().zip(material).enumerate() {
        let requested = requested_version(reference, index)?;
        if reference.source != skill.source
            || reference.id != skill.id
            || requested
                .is_some_and(|version| canonical_ornn_version(version) && version != skill.version)
        {
            return Err(invalid(
                index,
                "skill selection changed the reference identity or literal pin",
            ));
        }
    }
    Ok(())
}

// formal: blocked — Bounded legacy material and BTreeSet distinct identity validation | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
pub fn validate_material(material: &[ResolvedAgentSkill]) -> Result<(), AgentSkillResolutionError> {
    if material.len() > MAX_REFERENCES {
        return Err(invalid(0, "skill selection exceeds the reference limit"));
    }
    let mut ids = std::collections::BTreeSet::new();
    for (index, skill) in material.iter().enumerate() {
        if !matches!(skill.source, SkillSource::Ornn)
            || !safe_skill_id(skill.id.as_str())
            || skill
                .name
                .as_deref()
                .is_some_and(|name| !safe_skill_name(name))
            || !ids.insert(skill.id.as_str())
            || !canonical_ornn_version(&skill.version)
            || !canonical_sha256(&skill.archive_sha256)
        {
            return Err(invalid(index, "persisted skill selection is invalid"));
        }
    }
    Ok(())
}

// formal: blocked — Byte-level runtime identifier syntax and length | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
pub fn safe_skill_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

// formal: blocked — String split and decimal component syntax | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
pub fn canonical_ornn_version(version: &str) -> bool {
    version.len() <= 20
        && version
            .split_once('.')
            .is_some_and(|(major, minor)| canonical_decimal(major) && canonical_decimal(minor))
}

// formal: blocked — UTF-8 trim, control characters and length validation | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
pub fn safe_skill_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && name.trim() == name
        && !name.chars().any(char::is_control)
}

// formal: blocked — String byte digit syntax and canonical leading zero | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
fn canonical_decimal(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && (value == "0" || !value.starts_with('0'))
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

// formal: blocked — URL library host, size and absence of credentials and fragments | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
fn valid_url(url: &reqwest::Url) -> bool {
    url.as_str().len() <= MAX_URL_BYTES
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
}

// formal: blocked — URL library canonical HTTPS origin validation | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
pub fn parse_platform_origin(raw: &str) -> Result<reqwest::Url, String> {
    let parsed = reqwest::Url::parse(raw)
        .map_err(|_| "agent skill platform origin is not a valid URL".to_string())?;
    let canonical = parsed.origin().ascii_serialization();
    if raw.len() > MAX_URL_BYTES
        || parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || raw != canonical
    {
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
