use cma_runtime::desktop_admission::DesktopSession;
use cma_runtime::desktop_admission_plan::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_challenge_request(sandbox: &str, receiver: &str, runtime: &str) {
    let visible = "r";
    let spaces = "  ";
    let visible_bytes = visible.as_bytes();
    let spaces_bytes = spaces.as_bytes();
    proof {
        reveal_strlit("r");
        reveal_strlit("  ");
        reveal_strlit("sandbox");
        reveal_strlit("other");
        assert(vstd::string::is_ascii(visible) && vstd::string::is_ascii(spaces));
        vstd::string::is_ascii_spec_bytes(visible);
        vstd::string::is_ascii_spec_bytes(spaces);
        assert(visible_bytes@.len() <= 512 && spaces_bytes@.len() <= 512);
        assert(!visible@[0].is_whitespace());
        assert(exists|i: int| 0 <= i < visible@.len() && !(#[trigger] visible@[i]).is_whitespace());
        assert forall|i: int| 0 <= i < spaces@.len()
            implies (#[trigger] spaces@[i]).is_whitespace() by {
            assert(i == 0 || i == 1);
        }
    }
    let exact = desktop_challenge_request("sandbox", "sandbox", visible);
    let blank = desktop_challenge_request("sandbox", "sandbox", spaces);
    let foreign = desktop_challenge_request("sandbox", "other", "runtime");
    assert(exact && !blank && !foreign); // checks desktop_challenge_request_rule as admission-plan-challenge with desktop_admission_plan_client::check_challenge_request in desktop_admission_plan::desktop_challenge_request_contract
    let accepted = desktop_challenge_request(sandbox, receiver, runtime);
    assert(accepted ==> sandbox@ == receiver@ && runtime.spec_bytes().len() <= 512);
}

pub fn check_confirmation_mode(previous: Option<u64>) {
    let fresh = desktop_confirmation_mode::<u64>(None);
    let renewal = desktop_confirmation_mode(Some(17u64));
    assert(fresh is Fresh && renewal == DesktopConfirmationMode::Renewal(17u64)); // checks desktop_confirmation_mode_rule as admission-plan-confirmation with desktop_admission_plan_client::check_confirmation_mode in desktop_admission_plan::desktop_confirmation_mode_contract
    let mode = desktop_confirmation_mode(previous);
    assert(mode matches DesktopConfirmationMode::Renewal(owner) ==> previous == Some(owner));
}

pub fn check_takeover(existing: Option<u64>, offered: DesktopSession<'_>, revision: u64) {
    let current = DesktopSession { sandbox: "sandbox", runtime: "runtime", boot: None, session: "session", epoch: 7 };
    let repeated = desktop_takeover(Some(7u64), current, u64::MAX);
    let exhausted = desktop_takeover(Some(6u64), current, u64::MAX);
    let accepted = desktop_takeover(Some(6u64), current, 17);
    assert(repeated is Stale && exhausted is ClearDeadlineAndRefuse && accepted == DesktopTakeover::Advance(18u64)); // checks desktop_takeover_rule as admission-plan-takeover with desktop_admission_plan_client::check_takeover in desktop_admission_plan::desktop_takeover_contract
    let step = desktop_takeover(existing, offered, revision);
    assert(step matches DesktopTakeover::Advance(next) ==> next > revision && (existing is None || offered.epoch > existing->Some_0));
}

pub fn check_takeover_write(tasks_empty: bool) {
    let simple = desktop_takeover_write(true);
    let draining = desktop_takeover_write(false);
    assert(simple is InstallDirectly && draining is TombstoneBeforeDrain); // checks desktop_takeover_write_rule as admission-plan-write with desktop_admission_plan_client::check_takeover_write in desktop_admission_plan::desktop_takeover_write_contract
    let step = desktop_takeover_write(tasks_empty);
    assert(step is InstallDirectly ==> tasks_empty);
}

}
