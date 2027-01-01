use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub mod selection;
use selection::{
    check_policy_selection, policy_allows, writer_account_selection, writer_capability, PolicyMode,
    WriterAccounts,
};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum TaskExperienceCapability {
    TaskHomeAdmission,
    SuggestedFollowupAdmission,
    DesktopEnable,
    BrowserTakeover,
    ReplayPresentation,
    TaskAcceptanceAdmission,
    // Enable writes only after all durable log readers support the event.
    ToolExitCodes,
}

impl Default for PolicyMode {
    // formal: no decision — A policy that is not configured is disabled.
    fn default() -> Self {
        Self::Disabled
    }
}

#[derive(Debug, Clone, Default)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(try_from = "Configuration"))]
pub struct TaskExperiencePolicy {
    mode: PolicyMode,
    accounts: BTreeSet<String>,
    capabilities: BTreeSet<TaskExperienceCapability>,
}

#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
struct Configuration {
    mode: PolicyMode,
    accounts: Vec<String>,
    capabilities: Vec<TaskExperienceCapability>,
}

impl TryFrom<Configuration> for TaskExperiencePolicy {
    type Error = &'static str;

    // formal: core — Pass the mode and both lists, then keep them as sets. | task_experience::selection::check_policy_selection
    fn try_from(value: Configuration) -> Result<Self, Self::Error> {
        check_policy_selection(value.mode, &value.accounts, &value.capabilities)?;
        Ok(Self {
            mode: value.mode,
            accounts: value.accounts.into_iter().collect(),
            capabilities: value.capabilities.into_iter().collect(),
        })
    }
}

impl TaskExperiencePolicy {
    // formal: core — Look up the capability and the exact account, and pass the mode. | task_experience::selection::policy_allows
    pub fn allows(
        &self,
        account: &cma_types::SubjectId,
        capability: TaskExperienceCapability,
    ) -> bool {
        policy_allows(
            self.mode,
            self.capabilities.contains(&capability),
            self.accounts.contains(account.as_str()),
        )
    }
}

/// Admission of optional durable formats. Readers never consult this gate.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum TaskExperienceWriter {
    ToolOutput,
    ToolExitCodes,
    FeedbackDetails,
    Suggestions,
}

impl TaskExperiencePolicy {
    // formal: no decision — Ask the policy for the capability of this writer.
    pub fn allows_writer(
        &self,
        account: &cma_types::SubjectId,
        writer: TaskExperienceWriter,
    ) -> bool {
        self.allows(account, writer_capability(writer))
    }

    /// None admits all accounts; an empty selection admits no writers.
    /// Lets durable work queues select eligible owners without claiming other work.
    // formal: core — Look up the capability of the writer, then list nobody, the stored accounts, or no limit. | task_experience::selection::writer_account_selection
    pub fn writer_accounts(&self, writer: TaskExperienceWriter) -> Option<Vec<&str>> {
        let listed = self.capabilities.contains(&writer_capability(writer));
        match writer_account_selection(self.mode, listed) {
            WriterAccounts::Nobody => Some(Vec::new()),
            WriterAccounts::Listed => Some(self.accounts.iter().map(String::as_str).collect()),
            WriterAccounts::Everybody => None,
        }
    }
}
