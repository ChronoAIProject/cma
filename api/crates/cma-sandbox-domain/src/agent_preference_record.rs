//! The Agent title is shared by creation, preferences and stored records.

use serde::{Deserialize, Serialize};

use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_preference_record_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Default, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentPreferences {
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub title: Option<String>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub revision: u64,
}

impl PartialEq for AgentPreferences {
    // formal: core — Compare the retained preferences through same_agent_preferences. | agent_preference_record::same_agent_preferences
    fn eq(&self, other: &Self) -> bool {
        same_agent_preferences(self, other)
    }
}

// Rule — The retained preference title, including whether one exists, and its revision must both match.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures retained_agent_preferences_rule(left, right, equal)))]
pub fn same_agent_preferences(left: &AgentPreferences, right: &AgentPreferences) -> bool {
    left.revision == right.revision
        && match (&left.title, &right.title) {
            (None, None) => true,
            (Some(left), Some(right)) => left.as_str() == right.as_str(),
            _ => false,
        }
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
