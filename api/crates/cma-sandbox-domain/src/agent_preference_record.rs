//! The Agent title is shared by creation, preferences and stored records.

use serde::{Deserialize, Serialize};

use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_preference_record_spec.rs");

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPreferences {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub revision: u64,
}

impl AgentPreferences {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        if self
            .title
            .as_deref()
            .is_some_and(|title| !valid_title(title))
        {
            return Err(SandboxModelError::invalid_value("agent.preferences.title"));
        }
        Ok(())
    }
}

/// A name must already be trimmed. Count Unicode scalars, independent of UTF-8 width.
// Rule — Accept exactly 1 to 64 Unicode scalars with no controls or leading or trailing whitespace.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures valid_title_rule(title@, valid)))]
pub fn valid_title(title: &str) -> bool {
    let mut chars = title.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    !first.is_whitespace()
        && !chars.next_back().unwrap_or(first).is_whitespace()
        && title.chars().count() <= 64
        && !title.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control ==
                ((c as u32) < 32 || 127 <= (c as u32) < 160)))]
            |c: char| matches!(c, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}'),
        )
}
