use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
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

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    #[default]
    Disabled,
    Accounts,
    All,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(try_from = "Configuration")]
pub struct TaskExperiencePolicy {
    mode: Mode,
    accounts: BTreeSet<String>,
    capabilities: BTreeSet<TaskExperienceCapability>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Configuration {
    mode: Mode,
    accounts: Vec<String>,
    capabilities: Vec<TaskExperienceCapability>,
}

impl TryFrom<Configuration> for TaskExperiencePolicy {
    type Error = &'static str;

    // formal: open — Prove exact configuration refusal precedence and duplicate selection.
    fn try_from(value: Configuration) -> Result<Self, Self::Error> {
        if value.accounts.len() > 1000
            || value.accounts.iter().any(|account| {
                account.is_empty()
                    || account.len() > 256
                    || account
                        .chars()
                        .any(|character| character.is_control() || character.is_whitespace())
            })
            || (value.mode != Mode::Accounts && !value.accounts.is_empty())
            || (value.mode == Mode::Disabled && !value.capabilities.is_empty())
        {
            return Err("invalid task experience policy selection");
        }
        let accounts: BTreeSet<_> = value.accounts.iter().cloned().collect();
        let capabilities: BTreeSet<_> = value.capabilities.iter().copied().collect();
        if accounts.len() != value.accounts.len() || capabilities.len() != value.capabilities.len()
        {
            return Err("duplicate task experience policy selection");
        }
        Ok(Self {
            mode: value.mode,
            accounts,
            capabilities,
        })
    }
}

impl TaskExperiencePolicy {
    // formal: open — Prove capability and exact account membership by configured mode.
    pub fn allows(
        &self,
        account: &cma_types::SubjectId,
        capability: TaskExperienceCapability,
    ) -> bool {
        self.capabilities.contains(&capability)
            && match self.mode {
                Mode::Disabled => false,
                Mode::Accounts => self.accounts.contains(account.as_str()),
                Mode::All => true,
            }
    }
}

/// Admission of optional durable formats. Readers never consult this gate.
#[derive(Debug, Clone, Copy)]
pub enum TaskExperienceWriter {
    ToolOutput,
    ToolExitCodes,
    FeedbackDetails,
    Suggestions,
}

impl TaskExperienceWriter {
    // formal: open — Prove each durable writer uses its original capability gate.
    fn capability(self) -> TaskExperienceCapability {
        match self {
            Self::ToolOutput | Self::FeedbackDetails => {
                TaskExperienceCapability::ReplayPresentation
            }
            Self::ToolExitCodes => TaskExperienceCapability::ToolExitCodes,
            Self::Suggestions => TaskExperienceCapability::SuggestedFollowupAdmission,
        }
    }
}

impl TaskExperiencePolicy {
    pub fn allows_writer(
        &self,
        account: &cma_types::SubjectId,
        writer: TaskExperienceWriter,
    ) -> bool {
        self.allows(account, writer.capability())
    }

    /// None admits all accounts; an empty selection admits no writers.
    /// Lets durable work queues select eligible owners without claiming other work.
    // formal: open — Prove the exact allowed set or all accounts for the requested writer.
    pub fn writer_accounts(&self, writer: TaskExperienceWriter) -> Option<Vec<&str>> {
        if !self.capabilities.contains(&writer.capability()) || self.mode == Mode::Disabled {
            return Some(Vec::new());
        }
        match self.mode {
            Mode::All => None,
            _ => Some(self.accounts.iter().map(String::as_str).collect()),
        }
    }
}
