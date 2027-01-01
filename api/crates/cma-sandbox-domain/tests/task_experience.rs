use cma_sandbox_domain::task_experience::selection::{
    capabilities_listed_once, check_policy_selection, names_listed_once, policy_account_valid,
    policy_allows, writer_account_selection, writer_capability, PolicyMode, WriterAccounts,
};
use cma_sandbox_domain::task_experience::{
    TaskExperienceCapability, TaskExperiencePolicy, TaskExperienceWriter,
};
use cma_types::SubjectId;
use serde_json::{json, Value};
use TaskExperienceCapability::*;

const INVALID: &str = "invalid task experience policy selection";
const DUPLICATE: &str = "duplicate task experience policy selection";
const MODES: [(&str, PolicyMode); 3] = [
    ("disabled", PolicyMode::Disabled),
    ("accounts", PolicyMode::Accounts),
    ("all", PolicyMode::All),
];
const CAPABILITIES: [(&str, TaskExperienceCapability); 7] = [
    ("task_home_admission", TaskHomeAdmission),
    ("suggested_followup_admission", SuggestedFollowupAdmission),
    ("desktop_enable", DesktopEnable),
    ("browser_takeover", BrowserTakeover),
    ("replay_presentation", ReplayPresentation),
    ("task_acceptance_admission", TaskAcceptanceAdmission),
    ("tool_exit_codes", ToolExitCodes),
];
const WRITERS: [(TaskExperienceWriter, TaskExperienceCapability); 4] = [
    (TaskExperienceWriter::ToolOutput, ReplayPresentation),
    (TaskExperienceWriter::ToolExitCodes, ToolExitCodes),
    (TaskExperienceWriter::FeedbackDetails, ReplayPresentation),
    (
        TaskExperienceWriter::Suggestions,
        SuggestedFollowupAdmission,
    ),
];

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| name.to_string()).collect()
}

fn policy(
    mode: &str,
    accounts: Value,
    capabilities: Value,
) -> Result<TaskExperiencePolicy, String> {
    serde_json::from_value(
        json!({"mode": mode, "accounts": accounts, "capabilities": capabilities}),
    )
    .map_err(|error| error.to_string())
}

#[test]
fn an_account_has_a_plain_bounded_name() {
    assert!(policy_account_valid("owner-a"));
    assert!(policy_account_valid(&"a".repeat(256)));
    assert!(policy_account_valid(&"é".repeat(128)));
    for refused in ["".into(), "a".repeat(257), "é".repeat(129), "a b".into()] {
        assert!(!policy_account_valid(&refused), "{refused:?}");
    }
    for character in '\0'..=char::MAX {
        assert_eq!(
            policy_account_valid(&format!("a{character}")),
            !character.is_control() && !character.is_whitespace(),
            "{character:?}"
        );
    }
}

#[test]
fn nothing_is_selected_twice() {
    assert!(names_listed_once(&[]));
    assert!(names_listed_once(&names(&["a", "b", "ab", "A"])));
    for twice in [&["a", "a"][..], &["a", "b", "a"], &["b", "a", "c", "a"]] {
        assert!(!names_listed_once(&names(twice)), "{twice:?}");
    }
    let every = CAPABILITIES.map(|(_, capability)| capability);
    assert!(capabilities_listed_once(&[]));
    assert!(capabilities_listed_once(&every));
    for (index, repeated) in every.iter().enumerate() {
        for end in index + 1..=every.len() {
            let mut listed = every[..end].to_vec();
            listed.push(*repeated);
            assert!(!capabilities_listed_once(&listed), "{listed:?}");
        }
    }
}

#[test]
fn a_wrong_selection_has_its_own_refusal() {
    let one = names(&["owner-a"]);
    let twice = names(&["owner-a", "owner-a"]);
    let check = check_policy_selection;
    assert_eq!(check(PolicyMode::Disabled, &[], &[]), Ok(()));
    assert_eq!(check(PolicyMode::Accounts, &one, &[ToolExitCodes]), Ok(()));
    assert_eq!(check(PolicyMode::Accounts, &[], &[ToolExitCodes]), Ok(()));
    assert_eq!(check(PolicyMode::All, &[], &[ToolExitCodes]), Ok(()));
    assert_eq!(check(PolicyMode::Disabled, &one, &[]), Err(INVALID));
    assert_eq!(check(PolicyMode::All, &one, &[]), Err(INVALID));
    assert_eq!(
        check(PolicyMode::Disabled, &[], &[ToolExitCodes]),
        Err(INVALID)
    );
    assert_eq!(check(PolicyMode::Accounts, &twice, &[]), Err(DUPLICATE));
    let repeated = [ToolExitCodes, ToolExitCodes];
    assert_eq!(check(PolicyMode::All, &[], &repeated), Err(DUPLICATE));
    // A wrong form is named before a repeated entry.
    let blank = names(&["owner-a", "owner-a", " "]);
    assert_eq!(check(PolicyMode::Accounts, &blank, &repeated), Err(INVALID));
    let many: Vec<_> = (0..1001).map(|index| format!("owner-{index}")).collect();
    assert_eq!(check(PolicyMode::Accounts, &many[..1000], &[]), Ok(()));
    assert_eq!(check(PolicyMode::Accounts, &many, &[]), Err(INVALID));
    // The same refusals leave the stored form.
    let refused = |accounts, capabilities| policy("accounts", accounts, capabilities).unwrap_err();
    assert_eq!(refused(json!(["a b"]), json!([])), INVALID);
    assert_eq!(refused(json!(["a", "a"]), json!([])), DUPLICATE);
    assert_eq!(
        refused(json!([]), json!(["desktop_enable", "desktop_enable"])),
        DUPLICATE
    );
}

/// The types as they were stored before their readers were written by hand.
mod before {
    #[derive(Debug, serde::Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum TaskExperienceCapability {
        TaskHomeAdmission,
        SuggestedFollowupAdmission,
        DesktopEnable,
        BrowserTakeover,
        ReplayPresentation,
        TaskAcceptanceAdmission,
        ToolExitCodes,
    }

    #[derive(Debug, serde::Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum Mode {
        Disabled,
        Accounts,
        All,
    }
}

#[test]
fn stored_names_and_their_refusals_stay_the_same() {
    fn told<T: std::fmt::Debug, E: std::fmt::Display>(read: Result<T, E>) -> String {
        match read {
            Ok(value) => format!("{value:?}"),
            Err(error) => error.to_string(),
        }
    }
    for (name, capability) in CAPABILITIES {
        let read = serde_json::from_value::<TaskExperienceCapability>(json!(name)).unwrap();
        assert_eq!(read, capability);
    }
    for (name, mode) in MODES {
        assert_eq!(
            serde_json::from_value::<PolicyMode>(json!(name)).unwrap(),
            mode
        );
    }
    let mut inputs: Vec<_> = CAPABILITIES.iter().map(|(name, _)| json!(name)).collect();
    inputs.extend(MODES.map(|(name, _)| json!(name)));
    inputs.extend([
        json!("other"),
        json!("Accounts"),
        json!(""),
        json!(null),
        json!(1),
        json!([]),
        json!(["all"]),
        json!({}),
        json!({"all": null}),
        json!({"all": 1}),
        json!({"tool_exit_codes": null}),
        json!({"tool_exit_codes": {}}),
        json!({"other": null}),
    ]);
    for input in inputs {
        let text = input.to_string();
        assert_eq!(
            told(serde_json::from_str::<TaskExperienceCapability>(&text)),
            told(serde_json::from_str::<before::TaskExperienceCapability>(
                &text
            )),
        );
        assert_eq!(
            told(serde_json::from_str::<PolicyMode>(&text)),
            told(serde_json::from_str::<before::Mode>(&text)),
        );
    }
}

#[test]
fn a_mode_decides_who_is_allowed() {
    for (_, mode) in MODES {
        for (capability, account) in [(false, false), (false, true), (true, false), (true, true)] {
            assert_eq!(
                policy_allows(mode, capability, account),
                capability
                    && match mode {
                        PolicyMode::Disabled => false,
                        PolicyMode::Accounts => account,
                        PolicyMode::All => true,
                    }
            );
        }
    }
    let (owner, other) = (SubjectId::new("owner-a"), SubjectId::new("owner-ab"));
    assert!(!TaskExperiencePolicy::default().allows(&owner, TaskHomeAdmission));
    let listed = policy(
        "accounts",
        json!(["owner-a"]),
        json!(["task_home_admission"]),
    )
    .unwrap();
    assert!(listed.allows(&owner, TaskHomeAdmission));
    assert!(!listed.allows(&other, TaskHomeAdmission));
    assert!(!listed.allows(&owner, DesktopEnable));
    let all = policy("all", json!([]), json!(["task_home_admission"])).unwrap();
    assert!(all.allows(&other, TaskHomeAdmission));
    assert!(!all.allows(&other, DesktopEnable));
}

#[test]
fn each_writer_needs_its_own_capability() {
    let owner = SubjectId::new("owner-a");
    for (_, mode) in MODES {
        assert_eq!(
            writer_account_selection(mode, false),
            WriterAccounts::Nobody
        );
    }
    let open = |mode| writer_account_selection(mode, true);
    assert_eq!(open(PolicyMode::Disabled), WriterAccounts::Nobody);
    assert_eq!(open(PolicyMode::Accounts), WriterAccounts::Listed);
    assert_eq!(open(PolicyMode::All), WriterAccounts::Everybody);
    for (writer, needed) in WRITERS {
        assert_eq!(writer_capability(writer), needed);
        for (name, capability) in CAPABILITIES {
            let writes = capability == needed;
            let listed = policy("accounts", json!(["owner-b", "owner-a"]), json!([name])).unwrap();
            assert_eq!(listed.allows_writer(&owner, writer), writes);
            let accounts: &[&str] = if writes { &["owner-a", "owner-b"] } else { &[] };
            assert_eq!(listed.writer_accounts(writer).as_deref(), Some(accounts));
            let all = policy("all", json!([]), json!([name])).unwrap();
            assert_eq!(all.allows_writer(&owner, writer), writes);
            assert_eq!(all.writer_accounts(writer), (!writes).then(Vec::new));
        }
        let disabled = TaskExperiencePolicy::default();
        assert!(!disabled.allows_writer(&owner, writer));
        assert_eq!(disabled.writer_accounts(writer), Some(Vec::new()));
    }
}
