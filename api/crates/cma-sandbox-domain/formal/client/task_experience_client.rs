use cma_sandbox_domain::task_experience::selection::*;
use cma_sandbox_domain::task_experience::{TaskExperienceCapability, TaskExperienceWriter};
use vstd::prelude::*;

verus! {

pub fn check_policy_account(plain: &str, blank: &str, long: &str)
    requires
        1 <= vstd::utf8::encode_utf8(plain@).len() <= 256,
        forall|i: int| 0 <= i < plain@.len() ==> !(#[trigger] plain@[i]).is_whitespace() && 32 <= (plain@[i] as u32) < 127,
        blank@.len() == 2, blank@[1].is_whitespace(),
        vstd::utf8::encode_utf8(long@).len() == 257,
{
    let valid = policy_account_valid(plain);
    let spaced = policy_account_valid(blank);
    let oversized = policy_account_valid(long);
    let ghost exact = valid && !spaced && !oversized;
    assert(exact); // checks policy_account_rule with task_experience_client::check_policy_account in task_experience::an_account_has_a_plain_bounded_name
}

pub fn check_listed_once(single: &[String], twice: &[String])
    requires
        single@.len() == 2, single@[0]@ != single@[1]@,
        twice@.len() == 3, twice@[0]@ == twice@[2]@,
{
    let once = names_listed_once(single);
    let again = names_listed_once(twice);
    let ghost exact = once && !again;
    assert(exact); // checks listed_once_rule with task_experience_client::check_listed_once in task_experience::nothing_is_selected_twice
}

pub fn check_capabilities_once(single: &[TaskExperienceCapability], twice: &[TaskExperienceCapability])
    requires
        single@ == seq![TaskExperienceCapability::DesktopEnable, TaskExperienceCapability::BrowserTakeover],
        twice@ == seq![TaskExperienceCapability::DesktopEnable, TaskExperienceCapability::BrowserTakeover, TaskExperienceCapability::DesktopEnable],
{
    let once = capabilities_listed_once(single);
    let again = capabilities_listed_once(twice);
    proof { assert(twice@[0] == twice@[2]); }
    let ghost exact = once && !again;
    assert(exact); // checks capabilities_once_rule with task_experience_client::check_capabilities_once in task_experience::nothing_is_selected_twice
}

pub fn check_selection(accounts: &[String], twice: &[String], capabilities: &[TaskExperienceCapability])
    requires
        accounts@.len() == 1, policy_account(accounts@[0]@),
        twice@.len() == 2, twice@[0]@ == accounts@[0]@, twice@[1]@ == accounts@[0]@,
        capabilities@ == seq![TaskExperienceCapability::ToolExitCodes],
{
    let accepted = check_policy_selection(PolicyMode::Accounts, accounts, capabilities);
    let disabled = check_policy_selection(PolicyMode::Disabled, accounts, capabilities);
    let repeated = check_policy_selection(PolicyMode::Accounts, twice, capabilities);
    let ghost exact = accepted is Ok
        && disabled is Err && disabled->Err_0@ == "invalid task experience policy selection"@
        && repeated is Err && repeated->Err_0@ == "duplicate task experience policy selection"@;
    assert(exact); // checks policy_selection_rule with task_experience_client::check_selection in task_experience::a_wrong_selection_has_its_own_refusal
}

pub fn check_policy_allows() {
    let everybody = policy_allows(PolicyMode::All, true, false);
    let listed = policy_allows(PolicyMode::Accounts, true, true);
    let stranger = policy_allows(PolicyMode::Accounts, true, false);
    let closed = policy_allows(PolicyMode::All, false, true);
    let disabled = policy_allows(PolicyMode::Disabled, true, true);
    let ghost exact = everybody && listed && !stranger && !closed && !disabled;
    assert(exact); // checks policy_allows_rule with task_experience_client::check_policy_allows in task_experience::a_mode_decides_who_is_allowed
}

pub fn check_writer_capability() {
    let output = writer_capability(TaskExperienceWriter::ToolOutput);
    let feedback = writer_capability(TaskExperienceWriter::FeedbackDetails);
    let codes = writer_capability(TaskExperienceWriter::ToolExitCodes);
    let suggestions = writer_capability(TaskExperienceWriter::Suggestions);
    let ghost exact = output is ReplayPresentation && feedback is ReplayPresentation
        && codes is ToolExitCodes && suggestions is SuggestedFollowupAdmission;
    assert(exact); // checks writer_capability_rule with task_experience_client::check_writer_capability in task_experience::each_writer_needs_its_own_capability
}

pub fn check_writer_accounts() {
    let everybody = writer_account_selection(PolicyMode::All, true);
    let listed = writer_account_selection(PolicyMode::Accounts, true);
    let closed = writer_account_selection(PolicyMode::All, false);
    let disabled = writer_account_selection(PolicyMode::Disabled, true);
    let ghost exact = everybody is Everybody && listed is Listed && closed is Nobody && disabled is Nobody;
    assert(exact); // checks writer_accounts_rule with task_experience_client::check_writer_accounts in task_experience::each_writer_needs_its_own_capability
}

} // verus!
