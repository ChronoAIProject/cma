//! The accounts and capabilities that a task experience policy selects.
use super::{TaskExperienceCapability, TaskExperienceWriter};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("selection_spec.rs");

/// How a policy selects its accounts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(rename = "Mode", expecting = "enum Mode", rename_all = "snake_case")
)]
pub enum PolicyMode {
    Disabled,
    Accounts,
    All,
}

/// The accounts for which a writer may write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriterAccounts {
    Nobody,
    Listed,
    Everybody,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_ACCOUNTS: usize = 1000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_ACCOUNT_BYTES: usize = 256;

// Rule — A selected account has a name of 1 to 256 bytes without a blank or a control character.
#[allow(clippy::needless_as_bytes, reason = "Verify the UTF-8 byte bound")]
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures policy_account_rule(account, valid)))]
pub fn policy_account_valid(account: &str) -> bool {
    let length = account.as_bytes().len();
    1 <= length
        && length <= MAX_ACCOUNT_BYTES
        && !account.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(refused: bool => ensures refused == unusable_character(scalar)))]
            |scalar: char| {
                scalar.is_whitespace() || matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}')
            },
        )
}

// Rule — No name stands twice in the list.
#[cfg_attr(verus_keep_ghost, verus_spec(once => ensures listed_once_rule(names@, once)))]
pub fn names_listed_once(names: &[String]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= names@.len(),
            forall|i: int, j: int| 0 <= i < j < index ==> (#[trigger] names@[i])@ != (#[trigger] names@[j])@,
        decreases names@.len() - index,
    ))]
    while index < names.len() {
        let mut earlier = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                earlier <= index < names@.len(),
                forall|i: int| 0 <= i < earlier ==> (#[trigger] names@[i])@ != names@[index as int]@,
            decreases index - earlier,
        ))]
        while earlier < index {
            if names[earlier].as_str() == names[index].as_str() {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! { assert(names@[earlier as int]@ == names@[index as int]@); }
                return false;
            }
            earlier += 1;
        }
        index += 1;
    }
    true
}

/// The place of a capability in the order of its type.
#[cfg_attr(verus_keep_ghost, verus_spec(place => ensures place == capability_place(capability)))]
fn place_of(capability: TaskExperienceCapability) -> u8 {
    match capability {
        TaskExperienceCapability::TaskHomeAdmission => 0,
        TaskExperienceCapability::SuggestedFollowupAdmission => 1,
        TaskExperienceCapability::DesktopEnable => 2,
        TaskExperienceCapability::BrowserTakeover => 3,
        TaskExperienceCapability::ReplayPresentation => 4,
        TaskExperienceCapability::TaskAcceptanceAdmission => 5,
        TaskExperienceCapability::ToolExitCodes => 6,
    }
}

// Rule — No capability stands twice in the list.
#[cfg_attr(verus_keep_ghost, verus_spec(once => ensures capabilities_once_rule(capabilities@, once)))]
pub fn capabilities_listed_once(capabilities: &[TaskExperienceCapability]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= capabilities@.len(),
            forall|i: int, j: int| 0 <= i < j < index ==> #[trigger] capabilities@[i] != #[trigger] capabilities@[j],
        decreases capabilities@.len() - index,
    ))]
    while index < capabilities.len() {
        let mut earlier = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                earlier <= index < capabilities@.len(),
                forall|i: int| 0 <= i < earlier ==> #[trigger] capabilities@[i] != capabilities@[index as int],
            decreases index - earlier,
        ))]
        while earlier < index {
            if place_of(capabilities[earlier]) == place_of(capabilities[index]) {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! { assert(capabilities@[earlier as int] == capabilities@[index as int]); }
                return false;
            }
            earlier += 1;
        }
        index += 1;
    }
    true
}

// Rule — A policy lists at most 1,000 valid accounts, only in the account mode, and no capability while it is disabled. After that, no account and no capability stands twice. Each refusal has its own text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures policy_selection_rule(mode, accounts@, capabilities@, result)))]
pub fn check_policy_selection(
    mode: PolicyMode,
    accounts: &[String],
    capabilities: &[TaskExperienceCapability],
) -> Result<(), &'static str> {
    let invalid = "invalid task experience policy selection";
    if accounts.len() > MAX_ACCOUNTS
        || (!accounts.is_empty() && !matches!(mode, PolicyMode::Accounts))
        || (!capabilities.is_empty() && matches!(mode, PolicyMode::Disabled))
    {
        return Err(invalid);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= accounts@.len() <= 1000,
            accounts@.len() > 0 ==> mode is Accounts,
            capabilities@.len() > 0 ==> !(mode is Disabled),
            invalid@ == "invalid task experience policy selection"@,
            forall|i: int| 0 <= i < index ==> policy_account(#[trigger] accounts@[i]@),
        decreases accounts@.len() - index,
    ))]
    while index < accounts.len() {
        if !policy_account_valid(accounts[index].as_str()) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!policy_account(accounts@[index as int]@)); }
            return Err(invalid);
        }
        index += 1;
    }
    if !names_listed_once(accounts) || !capabilities_listed_once(capabilities) {
        return Err("duplicate task experience policy selection");
    }
    Ok(())
}

// Rule — A listed capability is open to every account in the mode for all, and to a listed account in the account mode.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures policy_allows_rule(mode, listed_capability, listed_account, allowed)))]
pub fn policy_allows(mode: PolicyMode, listed_capability: bool, listed_account: bool) -> bool {
    listed_capability
        && match mode {
            PolicyMode::Disabled => false,
            PolicyMode::Accounts => listed_account,
            PolicyMode::All => true,
        }
}

// Rule — Each writer uses the capability of the feature that shows what it writes.
#[cfg_attr(verus_keep_ghost, verus_spec(capability => ensures writer_capability_rule(writer, capability)))]
pub fn writer_capability(writer: TaskExperienceWriter) -> TaskExperienceCapability {
    match writer {
        TaskExperienceWriter::ToolOutput | TaskExperienceWriter::FeedbackDetails => {
            TaskExperienceCapability::ReplayPresentation
        }
        TaskExperienceWriter::ToolExitCodes => TaskExperienceCapability::ToolExitCodes,
        TaskExperienceWriter::Suggestions => TaskExperienceCapability::SuggestedFollowupAdmission,
    }
}

// Rule — A writer writes for nobody without its capability or while the policy is disabled, for the listed accounts in the account mode, and otherwise for everybody.
#[cfg_attr(verus_keep_ghost, verus_spec(accounts => ensures writer_accounts_rule(mode, listed_capability, accounts)))]
pub fn writer_account_selection(mode: PolicyMode, listed_capability: bool) -> WriterAccounts {
    match mode {
        PolicyMode::Accounts if listed_capability => WriterAccounts::Listed,
        PolicyMode::All if listed_capability => WriterAccounts::Everybody,
        _ => WriterAccounts::Nobody,
    }
}
