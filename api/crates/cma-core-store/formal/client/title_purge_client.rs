use cma_core_store::agent_title_state::effect::purge_rules::*;
use vstd::prelude::*;

verus! {

fn check_title_purge_route<T>(custody: TitlePurgeCustody<T>, answer: T) {
    let answered = title_purge_route(TitlePurgeCustody::Retained { result: Some(answer), expires: 46_000 });
    assert(answered == TitlePurgeRoute::VerifyProvenance);
    let open = title_purge_route(TitlePurgeCustody::Retained { result: None::<T>, expires: 46_000 });
    assert(open == TitlePurgeRoute::CheckDeadline(46_000)); // checks title_purge_route_rule with check_title_purge_route in title_purge::every_custody_has_one_route
    let ghost read = custody;
    let route = title_purge_route(custody);
    proof {
        match read {
            TitlePurgeCustody::Legacy | TitlePurgeCustody::Ready => assert(route == TitlePurgeRoute::Skip),
            TitlePurgeCustody::LegacyUnknown | TitlePurgeCustody::Retained { result: Some(_), .. } => assert(route == TitlePurgeRoute::VerifyProvenance),
            TitlePurgeCustody::Retained { result: None, expires } => assert(route == TitlePurgeRoute::CheckDeadline(expires)),
        }
    }
}

fn check_title_purge_deadline(expires: u64) {
    let max = title_purge_deadline(i64::MAX as u64);
    let overflow = title_purge_deadline(i64::MAX as u64 + 1);
    assert(max == Some(i64::MAX) && overflow.is_none()); // checks title_purge_deadline_rule with check_title_purge_deadline in title_purge::the_deadline_is_signed_and_inclusive
    let deadline = title_purge_deadline(expires);
    assert(deadline.is_some() == (expires <= i64::MAX as u64));
    assert(deadline.is_some() ==> deadline.unwrap() as int == expires as int);
}

fn check_title_purge_elapsed(now: i64, deadline: i64) {
    let exact = title_purge_elapsed(47_000, 47_000);
    let before = title_purge_elapsed(46_999, 47_000);
    assert(exact && !before); // checks title_purge_elapsed_rule with check_title_purge_elapsed in title_purge::the_deadline_is_signed_and_inclusive
    let elapsed = title_purge_elapsed(now, deadline);
    assert(elapsed == (now >= deadline));
}

fn check_title_purge_identity() {
    let missing = title_purge_identity::<u8>(None);
    let kept = title_purge_identity::<u8>(Some(Ok(())));
    let unreadable = title_purge_identity::<u8>(Some(Err(7)));
    assert((missing matches TitlePurgeIdentity::Missing) && (kept matches TitlePurgeIdentity::Kept) && (unreadable matches TitlePurgeIdentity::Unreadable(error) && error == 7)); // checks title_purge_identity_rule with check_title_purge_identity in title_purge::only_a_readable_creation_row_keeps_the_identity
}

}
