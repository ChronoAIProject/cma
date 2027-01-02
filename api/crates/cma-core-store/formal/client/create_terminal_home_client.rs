use cma_core_store::create_rollback::terminal_home::{
    terminal_detached_home, terminal_home_ack_matches, terminal_home_ack_one_answer,
    terminal_home_ack_result, terminal_home_dispatch_matches, terminal_home_read,
    TerminalDetachedHome, TerminalDetachedStep, TerminalHomeAck, TerminalHomeDispatch,
    TerminalHomeParent, TerminalHomeRead,
};
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {

pub fn check_terminal_detached_home(matches: bool, dispatch: bool) {
    let decoded = terminal_detached_home::<u64, u64>(TerminalDetachedHome::Decoded {
        matches_expected: matches, has_dispatch: dispatch,
    });
    let selected = terminal_detached_home(TerminalDetachedHome::Stored { row: Some(41u64), expected: Some(17u64) });
    let absent = terminal_detached_home(TerminalDetachedHome::Stored { row: None::<u64>, expected: Some(17u64) });
    let unexpected = terminal_detached_home(TerminalDetachedHome::Stored { row: Some(41u64), expected: None::<u64> });
    let ordinary = terminal_detached_home::<u64, u64>(TerminalDetachedHome::Stored { row: None, expected: None });
    let detached = terminal_detached_home::<u64, u64>(TerminalDetachedHome::FailedHome {
        released: false, has_native_pool: false,
    });
    let released = terminal_detached_home::<u64, u64>(TerminalDetachedHome::FailedHome {
        released: true, has_native_pool: false,
    });
    assert((decoded is CheckFailedHome <==> matches && !dispatch) && (selected matches TerminalDetachedStep::Decode { row, expected } && row == 41 && expected == 17) && absent is Conflict && unexpected is Conflict && ordinary is Ordinary && detached is CheckReceipt && released is Conflict); // checks terminal_detached_home_result with create_terminal_home_client::check_terminal_detached_home in create_terminal_home::detached_terminal_home_rejects_missing_or_mixed_authority
}

proof fn terminal_home_ack_matches_has_one_answer<'a, R, F: FnOnce(&'a R, &'a R) -> bool>(
    acknowledgement: TerminalHomeAck<'a, R>, same_receipt: F, one: bool, other: bool,
)
    requires
        terminal_home_ack_one_answer(acknowledgement, same_receipt),
        terminal_home_ack_result(acknowledgement, same_receipt, one),
        terminal_home_ack_result(acknowledgement, same_receipt, other),
    ensures
        one == other,
{
}

pub fn check_terminal_home_ack(original: &u64, observed: &u64) {
    let same = |left: &u64, right: &u64| -> (equal: bool) ensures equal == (*left == *right) {
        *left == *right
    };
    assert(same.ensures((original, observed), *original == *observed));
    let valid = terminal_home_ack_matches(
        TerminalHomeAck::Accepted { retained: Some(original), observed }, same,
    );
    let missing = terminal_home_ack_matches(
        TerminalHomeAck::Accepted { retained: None, observed: original }, same,
    );
    let outstanding = terminal_home_ack_matches(TerminalHomeAck::Observe, same);
    let other = terminal_home_ack_matches(TerminalHomeAck::Other { has_retained_receipt: false }, same);
    let retained = terminal_home_ack_matches(TerminalHomeAck::Other { has_retained_receipt: true }, same);
    assert((valid <==> *original == *observed) && !missing && outstanding && !other && retained); // checks terminal_home_ack_result with create_terminal_home_client::check_terminal_home_ack in create_terminal_home::terminal_home_requires_the_original_acknowledgement_or_dispatch
}

pub fn check_terminal_home_read(request: &u64) {
    let route = terminal_home_read(MajorOpKind::ProvisionSandbox, Some(TerminalHomeParent {
        request, released: false, has_receipt: false, has_native_pool: false,
    }), true);
    let attached = terminal_home_read(MajorOpKind::ProvisionSandbox, Some(TerminalHomeParent {
        request, released: false, has_receipt: true, has_native_pool: false,
    }), true);
    let absent = terminal_home_read::<u64>(MajorOpKind::ProvisionSandbox, None, true);
    let dispatch = terminal_home_read(MajorOpKind::ClaimPreparedSandbox, Some(TerminalHomeParent {
        request, released: false, has_receipt: false, has_native_pool: false,
    }), true);
    let no_pending = terminal_home_read(MajorOpKind::ProvisionSandbox, Some(TerminalHomeParent {
        request, released: false, has_receipt: false, has_native_pool: false,
    }), false);
    assert((route matches TerminalHomeRead::ReadAcknowledgement(original) && original == request) && (dispatch matches TerminalHomeRead::CheckDispatch(original) && original == request) && (no_pending matches TerminalHomeRead::CheckDispatch(original) && original == request) && attached is Confirmed && absent is ConfirmAbsentDispatch); // checks terminal_home_read_result with create_terminal_home_client::check_terminal_home_read in create_terminal_home::terminal_home_requires_the_original_acknowledgement_or_dispatch
}

pub fn check_terminal_home_dispatch(pending: bool, stored: TerminalHomeDispatch) {
    let valid = terminal_home_dispatch_matches(pending, stored);
    let exact = terminal_home_dispatch_matches(true, TerminalHomeDispatch::Exact);
    let missing = terminal_home_dispatch_matches(true, TerminalHomeDispatch::Absent);
    let outstanding = terminal_home_dispatch_matches(false, TerminalHomeDispatch::Other);
    assert((valid <==> (pending && stored is Exact || !pending && stored is Absent)) && exact && !missing && !outstanding); // checks terminal_home_dispatch_result with create_terminal_home_client::check_terminal_home_dispatch in create_terminal_home::terminal_home_requires_the_original_acknowledgement_or_dispatch
}

}
