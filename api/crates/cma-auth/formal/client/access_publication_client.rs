use cma_auth::access_publication::*;
use cma_auth::person_access::{RowState, StoredAccess};
use vstd::prelude::*;

verus! {

pub fn check_binding_text() {
    let visible = binding_bytes_are_graphic(&[33u8, 126]);
    let space = binding_bytes_are_graphic(&[33u8, 32]);
    let del = binding_bytes_are_graphic(&[127u8]);
    let empty = binding_bytes_are_graphic(&[]);
    assert(visible && !space && !del);
    assert(empty); // checks binding_text_rule with access_publication_client::check_binding_text in access_publication::binding_text_has_exact_ascii_limits
}

pub fn check_publication(mark: &str, version: RowState, id: &str) {
    let expected = SignInSubject::Current { incarnation: "row", revision: 9 };
    let unsupported = publication(Observation::Unsupported { writing: true });
    let guard = publication(Observation::Fence {
        before: mark, now: Some(mark), closed: None, expected,
    });
    let exact = publication(Observation::Fence {
        before: mark, now: Some(mark), closed: Some(false), expected,
    });
    let closed = publication(Observation::Fence {
        before: mark, now: Some(mark), closed: Some(true), expected,
    });
    let stale = publication(Observation::Fence {
        before: mark, now: None, closed: Some(false), expected,
    });
    assert(unsupported is Refuse && guard is CheckStanding && exact == Action::Write(expected));
    assert(stale is Refuse && closed is Refuse);
    let bad = publication(Observation::Mark { owner: false, present: true, text: None, stage: MarkRead::Initial });
    let lost = publication(Observation::Mark { owner: true, present: false, text: None, stage: MarkRead::Winner });
    let new = publication(Observation::Mark { owner: true, present: false, text: None, stage: MarkRead::Memory });
    let denied = publication(Observation::Admission { closed: true, reuse: true });
    assert(bad is InvalidOwner && lost is Unavailable && new is CreateMark && denied is Closed);
    let fault = publication(Observation::Write { refused: true, uncertain: true });
    let retry = publication(Observation::Finish { admission: true, outcome: Transaction::ConfirmedRetry });
    let refused = publication(Observation::Finish { admission: false, outcome: Transaction::ConfirmedRetry });
    let uncertain = publication(Observation::Finish { admission: false, outcome: Transaction::Uncertain });
    let written = publication(Observation::Finish { admission: false, outcome: Transaction::Written });
    let committed = publication(Observation::Finish { admission: false, outcome: Transaction::Committed });
    assert(fault is Reconcile && retry is RetryTransaction && refused is Refuse);
    assert(written is Commit && committed is Confirmed && uncertain is Unavailable);
    let pending = publication(Observation::Write { refused: false, uncertain: true });
    let success = publication(Observation::Write { refused: false, uncertain: false });
    assert(pending is Pending && success is WakeAndRead);
    let stored = publication(Observation::Readback {
        offered: id, pending: Some(SignInSubject::Absent), read: Some(version),
        owner: true, valid: true, stored: Some(id),
    });
    let legacy = publication(Observation::Readback {
        offered: id, pending: Some(SignInSubject::Unfenced), read: Some(version),
        owner: true, valid: true, stored: Some(id),
    });
    assert(legacy is Unavailable);
    let unread = publication(Observation::Readback {
        offered: id, pending: None, read: None, owner: true, valid: true, stored: Some(id),
    });
    let displaced = publication(Observation::Readback {
        offered: id, pending: None, read: Some(RowState::Absent), owner: false, valid: false, stored: None,
    });
    let other = publication(Observation::Winner {
        owner: false, stored: Some(StoredAccess::Working), incarnation: true, pair: true,
    });
    assert(stored is Keep && unread is Unavailable && displaced is GiveBack);
    let foreign = publication(Observation::Winner {
        owner: false, stored: None, incarnation: true, pair: true,
    });
    let recovered = publication(Observation::Winner {
        owner: true, stored: None, incarnation: true, pair: true,
    });
    assert(other is Unavailable && foreign is Unavailable);
    assert(recovered == (Action::CheckAccess { wake: true }));
    let unique = publication(Observation::Selection { rows: Some(2), owner: Some(true), id: true, key: true });
    let absent = publication(Observation::Selection { rows: Some(1), owner: Some(true), id: false, key: false });
    let damaged = publication(Observation::Selection { rows: Some(1), owner: Some(true), id: false, key: true });
    let receipt = publication(Observation::Receipt {owner:true, lease:Some(false)});
    assert(unique is Unavailable && absent is Done && damaged is Invalid && receipt is Unavailable);
    let known = publication(Observation::KeyRejected("InvalidEncoding"));
    let warn = publication(Observation::Return(Return::Malformed));
    let local = publication(Observation::Return(Return::Unavailable));
    let attempt = publication(Observation::Return(Return::Attempted));
    assert(known is Invalid && warn is Warn && local is Unavailable && attempt is Done);
    let bad_id = publication(Observation::Binding { id: &[46u8, 46], purpose: Binding::Returning { endpoint:true } });
    let token = Issued {
        error:false, refresh:false, bearer:true, lifetime:300, token:&[65u8],
        count:5, scopes:[true; 5], services:true, limited:Some(false), expiry:Some(true),
    };
    let dot = publication(Observation::Binding { id: &[46u8], purpose: Binding::Inspect });
    let early = publication(Observation::Binding { id: &[65u8], purpose: Binding::Created(Some(Issued { expiry:None, ..token })) });
    let bad = publication(Observation::Binding { id: &[65u8], purpose: Binding::Created(Some(Issued { expiry:None, refresh:true, ..token })) });
    assert(dot is NoPair && early is CheckExpiry && bad is Reconcile);
    let short = publication(Observation::Binding { id:&[105u8, 100], purpose:Binding::Created(Some(token)) });
    let long = publication(Observation::Binding { id:&[105u8, 100], purpose:Binding::Created(Some(Issued { lifetime:301, ..token })) });
    let limited = publication(Observation::Binding { id:&[105u8, 100], purpose:Binding::Created(Some(Issued { limited:None, ..token })) });
    assert(bad_id is Invalid && short is Accept && long is Reconcile && limited is Reconcile);
    let limit = i64::MAX as u64;
    let last = publication(Observation::Offer {
        stored: StoredAccess::UsedUp, owner: true, leased: false, valid: true,
        revision: limit - 1, generation: 1,
    });
    let exhausted = publication(Observation::Offer {
        stored: StoredAccess::UsedUp, owner: true, leased: false, valid: true,
        revision: limit, generation: 1,
    });
    assert(last == (Action::Replace { revision: limit, generation: 2 }));
    assert(exhausted is Reconcile);
    let late = publication(Observation::Readback {
        offered: id, pending: Some(SignInSubject::Absent), read: Some(version),
        owner: true, valid: true, stored: None,
    });
    assert(late is Unavailable); // checks publication_rule with access_publication_client::check_publication in access_publication::only_a_proven_displacement_permits_return
}

}
