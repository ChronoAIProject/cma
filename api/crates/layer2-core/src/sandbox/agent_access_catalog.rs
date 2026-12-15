use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::agent_access::AgentAccessError;
use crate::{profiles::authoring::AuthoringCredential, ServiceId, SubjectId};

pub const MAX_CATALOG_ROWS: usize = 1_000;
const MAX_LOOKUP_BYTES: usize = 128;
const MAX_LABEL_BYTES: usize = 256;
const DEFAULT_LIMIT: usize = 10;
const MAX_LIMIT: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestableService {
    pub catalog_id: String,
    pub slug: String,
    pub name: String,
    #[serde(skip)]
    pub approval_fingerprint: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogBinding {
    pub slug: ServiceId,
    pub catalog_id: String,
    pub approval_fingerprint: String,
}

#[derive(Clone, Debug)]
pub struct RequestableCatalog {
    entries: Vec<RequestableService>,
    slug_collisions: BTreeSet<String>,
    owner_connections: Option<BTreeMap<String, ServiceId>>,
}

#[async_trait::async_trait]
pub trait RequestableCatalogSource: Send + Sync {
    async fn requestable_catalog(
        &self,
        owner: &SubjectId,
        credential: Option<&AuthoringCredential>,
    ) -> Result<RequestableCatalog, AgentAccessError>;
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum CatalogLookup {
    Search { query: String, limit: Option<usize> },
    CatalogId { catalog_id: String },
    Slug { slug: String },
}

impl CatalogLookup {
    pub fn validate(&self) -> Result<(), AgentAccessError> {
        let valid = match self {
            Self::Search { query, limit } => {
                safe_text(query, MAX_LOOKUP_BYTES)
                    && (1..=MAX_LIMIT).contains(&limit.unwrap_or(DEFAULT_LIMIT))
            }
            Self::CatalogId { catalog_id } => valid_catalog_id(catalog_id),
            Self::Slug { slug } => valid_slug(slug),
        };
        valid.then_some(()).ok_or(AgentAccessError::Invalid)
    }
}

#[derive(Serialize)]
pub struct SearchItem {
    #[serde(flatten)]
    service: RequestableService,
    requestable: bool,
    granted: bool,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CatalogSearch {
    Found { items: Vec<SearchItem>, more: bool },
    Unlisted,
    Unavailable { retryable: bool },
}

impl RequestableCatalog {
    pub fn new(mut entries: Vec<RequestableService>) -> Result<Self, AgentAccessError> {
        if entries.len() > MAX_CATALOG_ROWS {
            return Err(AgentAccessError::Unavailable);
        }
        let mut ids = BTreeSet::new();
        let mut slugs = BTreeSet::new();
        for entry in &entries {
            if !valid_catalog_id(&entry.catalog_id)
                || !valid_fingerprint(&entry.approval_fingerprint)
                || !valid_slug(&entry.slug)
                || !safe_text(&entry.name, MAX_LABEL_BYTES)
                || entry.name.contains(['<', '>'])
                || !ids.insert(entry.catalog_id.as_str())
                || !slugs.insert(entry.slug.as_str())
            {
                return Err(AgentAccessError::Unavailable);
            }
        }
        entries.sort_by(|left, right| left.name.cmp(&right.name).then(left.slug.cmp(&right.slug)));
        Ok(Self {
            entries,
            slug_collisions: BTreeSet::new(),
            owner_connections: None,
        })
    }

    pub fn with_owner_connections(
        mut self,
        collisions: BTreeSet<String>,
        connections: BTreeMap<String, ServiceId>,
    ) -> Self {
        self.slug_collisions = collisions;
        self.owner_connections = Some(connections);
        self
    }

    pub fn entries(&self) -> &[RequestableService] {
        &self.entries
    }

    pub fn find_slug(&self, slug: &str) -> Option<&RequestableService> {
        self.entries.iter().find(|entry| entry.slug == slug)
    }

    fn entry_for_binding(&self, slug: &str) -> Result<&RequestableService, AgentAccessError> {
        if self.slug_collisions.contains(slug) {
            return Err(AgentAccessError::CatalogSlugCollision);
        }
        self.find_slug(slug)
            .ok_or(AgentAccessError::CatalogUnlisted)
    }

    pub fn bind_missing(
        &self,
        services: &[ServiceId],
        effective: &[ServiceId],
    ) -> Result<Vec<CatalogBinding>, AgentAccessError> {
        services
            .iter()
            .filter(|service| !effective.contains(service))
            .map(|service| {
                let entry = self.entry_for_binding(service.as_str())?;
                Ok(CatalogBinding {
                    slug: service.clone(),
                    catalog_id: entry.catalog_id.clone(),
                    approval_fingerprint: entry.approval_fingerprint.clone(),
                })
            })
            .collect()
    }

    pub fn verify_bindings(&self, bindings: &[CatalogBinding]) -> Result<(), AgentAccessError> {
        for binding in bindings {
            let entry = self.entry_for_binding(binding.slug.as_str())?;
            if entry.catalog_id != binding.catalog_id
                || entry.approval_fingerprint != binding.approval_fingerprint
            {
                return Err(AgentAccessError::CatalogChanged);
            }
        }
        Ok(())
    }

    pub fn connection_checks(
        &self,
        bindings: &[CatalogBinding],
        services: &[ServiceId],
    ) -> Option<Vec<ServiceId>> {
        let connections = self.owner_connections.as_ref()?;
        let mut checks = BTreeSet::new();
        for service in services {
            let check = match bindings.iter().find(|binding| &binding.slug == service) {
                Some(binding) => connections.get(&binding.catalog_id)?,
                None => service,
            };
            checks.insert(check.clone());
        }
        Some(checks.into_iter().collect())
    }

    fn connection_present(&self, catalog_id: &str) -> bool {
        self.owner_connections
            .as_ref()
            .is_none_or(|connections| connections.contains_key(catalog_id))
    }

    pub fn lookup(
        &self,
        selector: &CatalogLookup,
        effective: &[ServiceId],
    ) -> Result<CatalogSearch, AgentAccessError> {
        selector.validate()?;
        let to_item = |service: &RequestableService| {
            let requestable = !self.slug_collisions.contains(&service.slug);
            SearchItem {
                service: service.clone(),
                requestable,
                granted: requestable
                    && self.connection_present(&service.catalog_id)
                    && effective.iter().any(|id| id.as_str() == service.slug),
            }
        };
        match selector {
            CatalogLookup::Search { query, limit } => {
                let query = query.to_lowercase();
                let limit = limit.unwrap_or(DEFAULT_LIMIT);
                let mut matches = self
                    .entries()
                    .iter()
                    .filter_map(|entry| {
                        let slug = entry.slug.to_ascii_lowercase();
                        let name = entry.name.to_lowercase();
                        (slug.contains(&query) || name.contains(&query))
                            .then_some((slug == query || name == query, entry))
                    })
                    .collect::<Vec<_>>();
                matches.sort_by_key(|(exact, _)| !exact);
                let more = matches.len() > limit;
                let items = matches
                    .into_iter()
                    .take(limit)
                    .map(|(_, entry)| to_item(entry))
                    .collect();
                Ok(CatalogSearch::Found { items, more })
            }
            CatalogLookup::CatalogId { catalog_id } => Ok(exact(
                self.entries()
                    .iter()
                    .find(|entry| entry.catalog_id == *catalog_id)
                    .map(to_item),
            )),
            CatalogLookup::Slug { slug } => Ok(exact(self.find_slug(slug).map(to_item))),
        }
    }
}

fn exact(item: Option<SearchItem>) -> CatalogSearch {
    match item {
        Some(item) => CatalogSearch::Found {
            items: vec![item],
            more: false,
        },
        None => CatalogSearch::Unlisted,
    }
}

fn valid_catalog_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_LOOKUP_BYTES
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':'))
}

fn valid_fingerprint(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn valid_slug(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_LOOKUP_BYTES
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn safe_text(value: &str, max_bytes: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_bytes
        && value.trim() == value
        && !value.chars().any(|ch| {
            ch.is_control()
                || matches!(
                    ch,
                    '\u{061c}'
                        | '\u{200b}'..='\u{200f}'
                        | '\u{2028}'..='\u{202e}'
                        | '\u{2060}'..='\u{206f}'
                        | '\u{feff}'
                )
        })
}

#[cfg(test)]
#[path = "agent_access_catalog_tests.rs"]
mod tests;
