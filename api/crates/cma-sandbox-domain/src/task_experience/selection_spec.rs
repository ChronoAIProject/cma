verus! {

pub open spec fn unusable_character(scalar: char) -> bool {
    scalar.is_whitespace() || (scalar as u32) < 32 || 127 <= (scalar as u32) < 160
}

pub open spec fn policy_account(name: Seq<char>) -> bool {
    &&& 1 <= vstd::utf8::encode_utf8(name).len() <= 256
    &&& forall|i: int| 0 <= i < name.len() ==> !unusable_character(#[trigger] name[i])
}

pub open spec fn policy_account_rule(account: &str, valid: bool) -> bool {
    valid == policy_account(account@)
}

pub open spec fn listed_once_rule(names: Seq<String>, once: bool) -> bool {
    once == forall|i: int, j: int| 0 <= i < j < names.len() ==> (#[trigger] names[i])@ != (#[trigger] names[j])@
}

pub open spec fn capability_place(capability: TaskExperienceCapability) -> u8 {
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

pub open spec fn capabilities_once_rule(capabilities: Seq<TaskExperienceCapability>, once: bool) -> bool {
    once == forall|i: int, j: int| 0 <= i < j < capabilities.len()
        ==> #[trigger] capabilities[i] != #[trigger] capabilities[j]
}

pub open spec fn policy_selection_rule(
    mode: PolicyMode, accounts: Seq<String>, capabilities: Seq<TaskExperienceCapability>, result: Result<(), &'static str>,
) -> bool {
    let formed = accounts.len() <= 1000
        && (accounts.len() > 0 ==> mode is Accounts)
        && (capabilities.len() > 0 ==> !(mode is Disabled))
        && forall|i: int| 0 <= i < accounts.len() ==> policy_account(#[trigger] accounts[i]@);
    let once = listed_once_rule(accounts, true) && capabilities_once_rule(capabilities, true);
    match result {
        Ok(()) => formed && once,
        Err(text) if formed => !once && text@ == "duplicate task experience policy selection"@,
        Err(text) => text@ == "invalid task experience policy selection"@,
    }
}

pub open spec fn policy_allows_rule(mode: PolicyMode, listed_capability: bool, listed_account: bool, allowed: bool) -> bool {
    allowed == (listed_capability && (mode is All || (mode is Accounts && listed_account)))
}

pub open spec fn writer_capability_rule(writer: TaskExperienceWriter, capability: TaskExperienceCapability) -> bool {
    match writer {
        TaskExperienceWriter::ToolOutput => capability is ReplayPresentation,
        TaskExperienceWriter::FeedbackDetails => capability is ReplayPresentation,
        TaskExperienceWriter::ToolExitCodes => capability is ToolExitCodes,
        TaskExperienceWriter::Suggestions => capability is SuggestedFollowupAdmission,
    }
}

pub open spec fn writer_accounts_rule(mode: PolicyMode, listed_capability: bool, accounts: WriterAccounts) -> bool {
    accounts == if !listed_capability || mode is Disabled {
        WriterAccounts::Nobody
    } else if mode is Accounts {
        WriterAccounts::Listed
    } else {
        WriterAccounts::Everybody
    }
}

} // verus!
