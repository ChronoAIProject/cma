use cma_core_store::agent_log_segments::startup_failure::notice::evidence::rules::*;
use vstd::prelude::*;

verus! {

pub fn a_notice_takes_the_next_numbers_of_its_claim() {
    let claim = NoticeClaim { operation: "start", revision: 7, position: 3, origin: 2 };
    let next = notice_numbers(&claim);
    let large = notice_numbers(&NoticeClaim { revision: 0x8000_0000_0000_0000, ..claim });
    let full = notice_numbers(&NoticeClaim { position: 0x7fff_ffff_ffff_ffff, ..claim });
    let both = notice_numbers(&NoticeClaim { revision: 0x7fff_ffff_ffff_ffff, position: 0x8000_0000_0000_0000, ..claim });
    assert(next == Ok::<_, NumbersRefusal>(NoticeNumbers { prior: 7, origin: 2, revision: 8, position: 4 }) && large == Err::<NoticeNumbers, _>(NumbersRefusal::TooLarge(NoticeNumber::Prior(0x8000_0000_0000_0000))) && full == Err::<NoticeNumbers, _>(NumbersRefusal::LastPosition) && both == Err::<NoticeNumbers, _>(NumbersRefusal::LastRevision)); // checks startup_notice_numbers_rule with agent_startup_notice_client::a_notice_takes_the_next_numbers_of_its_claim in agent_startup_notice::a_notice_filter_names_the_next_numbers
}

pub fn a_row_carries_only_its_own_notice(own: &str, other: &str, first: String, second: String, fault: u8)
    requires own@ != other@,
{
    let ghost (one, two) = (first@, second@);
    let numbers = NoticeNumbers { prior: 7, origin: 2, revision: 8, position: 4 };
    let notice = StoredNotice {
        operation: Some(own), payload: Some(own), prior: Some(7), origin: Some(2), revision: Some(8), position: Some(4),
    };
    let covered = notice_covers((Some(8), Some(4)), &notice, own, &numbers,
        move || -> (digest: Result<String, u8>) ensures digest == Ok::<String, u8>(first), { Ok(first) });
    let foreign = notice_covers((Some(8), Some(4)), &StoredNotice { operation: Some(other), ..notice }, own, &numbers,
        move || -> (digest: Result<String, u8>) ensures digest == Ok::<String, u8>(second), { Ok(second) });
    let unread = notice_covers((Some(8), Some(4)), &notice, own, &numbers,
        || -> (digest: Result<String, u8>) ensures digest == Err::<String, u8>(fault), { Err(fault) });
    assert(covered == Ok::<_, u8>(own@ == one) && foreign == Ok::<_, u8>(false) && unread == Err::<bool, u8>(fault)); // checks startup_notice_covers_rule with agent_startup_notice_client::a_row_carries_only_its_own_notice in agent_startup_notice::every_fact_of_a_notice_must_match
}

pub fn claimed_skills_are_never_left_out(held: bool, fault: u8) {
    let claimed = pinned_by_startup(Some(&3u8), || -> (pin: Result<bool, u8>) ensures pin == Ok::<bool, u8>(true), { Ok(true) });
    let own = pinned_by_startup(None::<&u8>, || -> (pin: Result<bool, u8>) ensures pin == Ok::<bool, u8>(held), { Ok(held) });
    let unread = pinned_by_startup(None::<&u8>, || -> (pin: Result<bool, u8>) ensures pin == Err::<bool, u8>(fault), { Err(fault) });
    assert(claimed == Ok::<_, u8>(false) && own == Ok::<_, u8>(held) && unread == Err::<bool, u8>(fault)); // checks startup_pin_rule with agent_startup_notice_client::claimed_skills_are_never_left_out in agent_startup_notice::a_record_matches_its_claim_or_its_notice
}

pub fn a_record_is_the_claimed_one_or_continues_it(fault: u8) {
    let equal = |a: &u64, b: &u64| -> (same: bool) ensures same == (*a == *b), { *a == *b };
    let none = || -> (earlier: Result<Option<u64>, u8>) ensures earlier == Ok::<Option<u64>, u8>(None), { Ok(None) };
    let own = startup_record_matches(&7u64, &7u64, equal, none);
    let changed = startup_record_matches(&8u64, &7u64, equal, none);
    let continued = startup_record_matches(&8u64, &7u64, equal,
        || -> (earlier: Result<Option<u64>, u8>) ensures earlier == Ok::<Option<u64>, u8>(Some(7)), { Ok(Some(7)) });
    let foreign = startup_record_matches(&8u64, &7u64, equal,
        || -> (earlier: Result<Option<u64>, u8>) ensures earlier == Ok::<Option<u64>, u8>(Some(9)), { Ok(Some(9)) });
    let unread = startup_record_matches(&8u64, &7u64, equal,
        || -> (earlier: Result<Option<u64>, u8>) ensures earlier == Err::<Option<u64>, u8>(fault), { Err(fault) });
    assert(own == Ok::<_, u8>(true) && changed == Ok::<_, u8>(false) && continued == Ok::<_, u8>(true) && foreign == Ok::<_, u8>(false) && unread == Err::<bool, u8>(fault)); // checks startup_record_rule with agent_startup_notice_client::a_record_is_the_claimed_one_or_continues_it in agent_startup_notice::a_record_matches_its_claim_or_its_notice
}

pub fn a_readback_continues_only_at_its_own_notice(own: &str, other: &str, payload: &str)
    requires own@ != other@,
{
    let claim = NoticeClaim { operation: own, revision: 7, position: 3, origin: 2 };
    let notice = StoredNotice {
        operation: Some(own), payload: Some(payload), prior: Some(7), origin: Some(2), revision: Some(8), position: Some(4),
    };
    let next = notice_use(&notice, &claim, Some(payload));
    let foreign = notice_use(&StoredNotice { operation: Some(other), ..notice }, &claim, Some(payload));
    let earlier = notice_use(&StoredNotice { prior: Some(6), ..notice }, &claim, Some(payload));
    let unsent = notice_use(&notice, &claim, None);
    let jumped = notice_use(&StoredNotice { revision: Some(9), ..notice }, &claim, Some(payload));
    let moved = notice_use(&StoredNotice { position: Some(5), ..notice }, &claim, Some(payload));
    assert(next == (NoticeUse::Continue { revision: 8, position: 4 }) && foreign is Unused && earlier is Unused && unsent is NoPayload && jumped is Conflict && moved is Conflict); // checks startup_notice_use_rule with agent_startup_notice_client::a_readback_continues_only_at_its_own_notice in agent_startup_notice::a_readback_continues_only_at_its_own_notice
}

pub fn a_notice_lies_inside_its_log(own: &str, other: &str)
    requires own@ != other@,
{
    let (last, beyond) = (notice_position(Some(own), own, Some(4), 4), notice_position(Some(own), own, Some(5), 4));
    let (foreign, first) = (notice_position(Some(other), own, Some(4), 4), notice_position(Some(own), own, Some(0), 4));
    let (unnamed, negative) = (notice_position(None, own, Some(4), 4), notice_position(Some(own), own, Some(-1), 4));
    assert(last == Some(4u64) && beyond is None && foreign is None && first is None && unnamed is None && negative is None); // checks startup_notice_position_rule with agent_startup_notice_client::a_notice_lies_inside_its_log in agent_startup_notice::a_notice_lies_inside_its_log
}

pub fn only_the_sign_in_row_records_a_notice(own: &str, other: &str, first: String, second: String, fault: u8)
    requires own@ != other@,
{
    let ghost (one, two) = (first@, second@);
    let row = notice_is_recorded((own, own), (4, 4), true, own,
        move || -> (digest: Result<String, u8>) ensures digest == Ok::<String, u8>(first), { Ok(first) });
    let another = notice_is_recorded((own, own), (4, 4), false, own,
        move || -> (digest: Result<String, u8>) ensures digest == Ok::<String, u8>(second), { Ok(second) });
    let unread = notice_is_recorded((own, own), (4, 4), true, own,
        || -> (digest: Result<String, u8>) ensures digest == Err::<String, u8>(fault), { Err(fault) });
    let foreign = notice_is_recorded((other, own), (4, 4), true, own,
        || -> (digest: Result<String, u8>) ensures digest == Err::<String, u8>(fault), { Err(fault) });
    assert(row == Ok::<_, u8>(one == own@) && another == Ok::<_, u8>(false) && unread == Err::<bool, u8>(fault) && foreign == Ok::<_, u8>(false)); // checks startup_notice_recorded_rule with agent_startup_notice_client::only_the_sign_in_row_records_a_notice in agent_startup_notice::only_the_sign_in_row_records_a_notice
}

/// The same inputs have one answer.
proof fn notice_covers_has_one_answer<E, Call4: FnOnce() -> Result<String, E>>(
    row: (Option<i64>, Option<i64>), notice: &StoredNotice<'_>, operation: &str, numbers: &NoticeNumbers, digest: Call4, one: Result<bool, E>, other: Result<bool, E>,
)
    requires
        cma_core_store::rules::answers_one_result(digest),
        startup_notice_covers_rule(row, notice, operation, numbers, digest, one),
        startup_notice_covers_rule(row, notice, operation, numbers, digest, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn pinned_by_startup_has_one_answer<S, E, Call1: FnOnce() -> Result<bool, E>>(
    claimed: Option<&S>, pin: Call1, one: Result<bool, E>, other: Result<bool, E>,
)
    requires
        cma_core_store::rules::answers_one_result(pin),
        startup_pin_rule(claimed, pin, one),
        startup_pin_rule(claimed, pin, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn startup_record_matches_has_one_answer<D, E, F: Fn(&D, &D) -> bool, Call3: FnOnce() -> Result<Option<D>, E>>(
    stored: &D, claimed: &D, same: F, before_notice: Call3, one: Result<bool, E>, other: Result<bool, E>,
)
    requires
        cma_core_store::rules::answers_one_result_for(same, stored, claimed), cma_core_store::rules::answers_one_result(before_notice),
        forall |earlier: D| #[trigger] before_notice.ensures((), Ok(Some(earlier)))
            ==> cma_core_store::rules::answers_one_result_for(same, &earlier, claimed),
        startup_record_rule(stored, claimed, same, before_notice, one),
        startup_record_rule(stored, claimed, same, before_notice, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn notice_is_recorded_has_one_answer<E, Call4: FnOnce() -> Result<String, E>>(
    agent: (&str, &str), position: (u64, u64), sign_in: bool, expected: &str, digest: Call4, one: Result<bool, E>, other: Result<bool, E>,
)
    requires
        cma_core_store::rules::answers_one_result(digest),
        startup_notice_recorded_rule(agent, position, sign_in, expected, digest, one),
        startup_notice_recorded_rule(agent, position, sign_in, expected, digest, other),
    ensures
        one == other,
{
}

}
