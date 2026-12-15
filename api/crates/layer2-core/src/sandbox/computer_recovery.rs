//! Advisory Computer capabilities. Effects remain with the existing command services.
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::EnvironmentAvailability as Availability;

pub(in crate::sandbox) const DESKTOP_REQUIREMENT: &str =
    "Live screen and browser controls require a Desktop Sandbox. Start or switch to a Desktop Sandbox.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Screen {
    AgentBrowser,
    Desktop,
    None,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Available,
    Unavailable,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    OpenScreen,
    EnableBrowser,
    TakeControl,
    Recheck,
    ManualReview,
}

#[derive(Debug, Serialize)]
pub struct RecoveryAction {
    pub kind: Action,
    pub entry: &'static [&'static str],
    pub required_authority: &'static str,
    pub effects: &'static str,
    pub completion_check: &'static str,
}

impl Action {
    fn describe(self) -> RecoveryAction {
        let (entry, required_authority, effects, completion_check): (
            &[&str], &str, &str, &str,
        ) = match self {
            Self::OpenScreen => (
                &["Computer", "Screen"],
                "Agent owner or authorized history viewer",
                "View the current Screen",
                "Read a current frame",
            ),
            Self::EnableBrowser => (
                &["Computer", "Screen", "Enable browser"],
                "Agent owner with enable permission and user consent",
                "Enable Browser for this Agent",
                "Read current Browser availability and an actual frame or operation receipt",
            ),
            Self::TakeControl => (
                &["Computer", "Screen", "Take control"],
                "Agent owner with control permission",
                "Transfer control of the current Browser",
                "Read back the current client's valid control lease before sending input",
            ),
            Self::Recheck => (
                &["Computer", "Screen", "Check again"],
                "Agent viewer",
                "Read the current Screen status once",
                "Read the refreshed capability facts",
            ),
            Self::ManualReview => (
                &["Original conversation", "Send message"],
                "Agent owner with permission to send in this conversation",
                "With explicit agreement, use the owner's browser and its own sign-in",
                "Read the actual observations from the original conversation and label them as user provided",
            ),
        };
        RecoveryAction {
            kind: self,
            entry,
            required_authority,
            effects,
            completion_check,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ComputerRecoveryPlan {
    pub schema_revision: u8,
    pub agent_id: String,
    pub subject_scope: &'static str,
    pub binding: String,
    pub permission_revision: u64,
    pub task_policy_revision: String,
    pub runtime_incarnation: Option<String>,
    pub observed_at: String,
    pub revalidate_at: Option<String>,
    pub access_revalidate_at: Option<String>,
    pub screen: Screen,
    pub control: State,
    pub enable: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desktop_requirement: Option<&'static str>,
    pub actions: Vec<RecoveryAction>,
}

pub(in crate::sandbox) struct Facts<'a> {
    pub browser: Option<Availability>,
    pub control_writable: bool,
    pub desktop: bool,
    pub live: bool,
    pub owner: bool,
    pub enable_policy: bool,
    pub takeover_policy: bool,
    pub manual: bool,
    pub incarnation: Option<&'a str>,
}

impl Facts<'_> {
    pub fn actions(self, desktop_sandbox: bool) -> (Screen, State, State, Vec<RecoveryAction>) {
        if !desktop_sandbox {
            let actions = (self.owner && self.manual)
                .then(|| Action::ManualReview.describe())
                .into_iter()
                .collect();
            return (
                Screen::None,
                State::Unavailable,
                State::Unavailable,
                actions,
            );
        }
        let browser_ready = self.live && self.incarnation.is_some();
        let browser_visible = browser_ready && self.browser == Some(Availability::Available);
        let screen = if browser_visible {
            Screen::AgentBrowser
        } else if self.desktop {
            Screen::Desktop
        } else if matches!(
            self.browser,
            None | Some(Availability::TemporarilyUnavailable)
        ) {
            Screen::Unknown
        } else {
            Screen::None
        };
        let take = browser_visible && self.owner && self.takeover_policy && self.control_writable;
        let enable = browser_ready
            && self.owner
            && self.enable_policy
            && self.browser == Some(Availability::NotEnabled)
            && !self.desktop;
        let state = |admitted, policy| {
            if admitted {
                State::Available
            } else if policy && screen == Screen::Unknown {
                State::Unknown
            } else {
                State::Unavailable
            }
        };
        let actions = [
            (
                matches!(screen, Screen::AgentBrowser | Screen::Desktop),
                Action::OpenScreen,
            ),
            (enable, Action::EnableBrowser),
            (take, Action::TakeControl),
            (screen == Screen::Unknown, Action::Recheck),
            (self.owner && self.manual, Action::ManualReview),
        ]
        .into_iter()
        .filter(|(available, _)| *available)
        .map(|(_, action)| action.describe())
        .collect();
        (
            screen,
            state(take, self.owner && self.takeover_policy),
            state(enable, self.owner && self.enable_policy),
            actions,
        )
    }
}

pub(in crate::sandbox) fn digest(value: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(value))
}

#[cfg(test)]
#[path = "computer_recovery/tests.rs"]
mod tests;

/// The deployment verifies the owner's actual credentials and returns only
/// advisory permission evidence, with no credential custody.
#[async_trait::async_trait]
pub trait ComputerRecoveryOwnerAuthority: Send + Sync {
    async fn current_permission(&self, owner: &crate::SubjectId) -> Option<OwnerPermission>;
}

#[derive(PartialEq, Eq)]
pub struct OwnerPermission {
    pub revision: String,
    pub expires_at: std::time::SystemTime,
}
