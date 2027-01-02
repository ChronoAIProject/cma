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

pub fn check_binding_type() {
    let mixed = binding_type_is_bearer(&[98u8, 69, 97, 82, 101, 82]);
    let extra = binding_type_is_bearer(&[66u8, 101, 97, 114, 101, 114, 32]);
    let wrong = binding_type_is_bearer(&[66u8, 101, 97, 114, 101, 120]);
    let empty = binding_type_is_bearer(&[]);
    assert(mixed && !extra && !wrong);
    assert(!empty); // checks binding_type_rule with access_publication_client::check_binding_type in access_binding::bearer_is_exactly_six_ascii_letters
}

pub fn check_mark_path(owner: &str, mark: &str, other: &str)
    requires mark@.len() > 0,
{
    let read = publication(Observation::Mark {
        owner, stored: Some(Some(owner)), present: true, text: Some(mark), stage: MarkRead::Initial,
    });
    let reuse = match read {
        Action::CheckStanding => publication(Observation::Admission { closed: false, reuse: true }),
        result => result,
    };
    let reused = match reuse {
        Action::UseMark => Some((owner, mark)),
        _ => None,
    };
    assert(read is CheckStanding && reused == Some((owner, mark)));
    let absent = publication(Observation::Mark {
        owner, stored: None, present: false, text: None, stage: MarkRead::Initial,
    });
    let fenced = match absent {
        Action::CreateMark => publication(Observation::Admission { closed: false, reuse: false }),
        result => result,
    };
    assert(absent is CreateMark && fenced is CreateMark);
    let winner = match fenced {
        Action::CreateMark => publication(Observation::Mark {
            owner, stored: Some(Some(owner)), present: true, text: Some(mark), stage: MarkRead::Winner,
        }),
        result => result,
    };
    let acquired = match winner {
        Action::UseMark => Some((owner, mark)),
        _ => None,
    };
    let missing = publication(Observation::Mark {
        owner, stored: Some(Some(owner)), present: false, text: None, stage: MarkRead::Winner,
    });
    let crossed = publication(Observation::Mark {
        owner, stored: Some(Some(other)), present: true, text: Some(mark), stage: MarkRead::Winner,
    });
    assert(acquired == reused && missing is Unavailable);
    assert(owner@ != other@ ==> crossed is InvalidOwner);
    if let Some((who, admitted)) = acquired {
        assert(who == owner && admitted == mark);
        let ready = publication(Observation::Prepare { mark: admitted, handle: true, expected: SignInSubject::Absent });
        let held = match ready {
            Action::TakeFence => publication(Observation::Fence {
                before: admitted, fence: MarkFence::Matched(1), closed: None, expected: SignInSubject::Absent,
            }),
            result => result,
        };
        let write = match held {
            Action::CheckStanding => publication(Observation::Fence {
                before: admitted, fence: MarkFence::Matched(1), closed: Some(false), expected: SignInSubject::Absent,
            }),
            result => result,
        };
        assert(ready is TakeFence && held is CheckStanding && write == Action::Write(SignInSubject::Absent));
    }
    let lost = publication(Observation::Fence {
        before: mark, fence: MarkFence::Matched(0), closed: None, expected: SignInSubject::Absent,
    });
    let multiple = publication(Observation::Fence {
        before: mark, fence: MarkFence::Matched(2), closed: Some(false), expected: SignInSubject::Absent,
    });
    assert(lost is Refuse && multiple is Refuse);
}

pub fn check_publication(mark: &str, version: RowState, id: &str) {
    let expected = SignInSubject::Current { incarnation: "row", revision: 9 };
    let unsupported = publication(Observation::Unsupported { writing: true });
    let guard = publication(Observation::Fence {
        before: mark, fence: MarkFence::Stored(Some(mark)), closed: None, expected,
    });
    let exact = publication(Observation::Fence {
        before: mark, fence: MarkFence::Stored(Some(mark)), closed: Some(false), expected,
    });
    let closed = publication(Observation::Fence {
        before: mark, fence: MarkFence::Stored(Some(mark)), closed: Some(true), expected,
    });
    let stale = publication(Observation::Fence {
        before: mark, fence: MarkFence::Stored(None), closed: Some(false), expected,
    });
    assert(unsupported is Refuse && guard is CheckStanding && exact == Action::Write(expected));
    assert(stale is Refuse && closed is Refuse);
    let bad = publication(Observation::Mark { owner: id, stored: Some(None), present: true, text: None, stage: MarkRead::Initial });
    let lost = publication(Observation::Mark { owner: id, stored: None, present: false, text: None, stage: MarkRead::Winner });
    let new = publication(Observation::Mark { owner: id, stored: None, present: false, text: None, stage: MarkRead::Memory });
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
    let unique = publication(Observation::Selection { rows: Some(2), owner: id, stored: Some(Some(id)), id: true, key: true });
    let absent = publication(Observation::Selection { rows: Some(1), owner: id, stored: Some(Some(id)), id: false, key: false });
    let damaged = publication(Observation::Selection { rows: Some(1), owner: id, stored: Some(Some(id)), id: false, key: true });
    let receipt = publication(Observation::Receipt {owner:true, lease:Some(false)});
    assert(unique is Unavailable && absent is Done && damaged is Invalid && receipt is Unavailable);
    let known = publication(Observation::KeyRejected("InvalidEncoding"));
    let warn = publication(Observation::Return(Return::Malformed));
    let local = publication(Observation::Return(Return::Unavailable));
    let attempt = publication(Observation::Return(Return::Attempted));
    assert(known is Invalid && warn is Warn && local is Unavailable && attempt is Done);
    let bad_id = publication(Observation::Binding { id: &[46u8, 46], purpose: Binding::Returning { endpoint:true } });
    let binding_id = &[105u8, 100];
    let token = Issued {
        error: false, refresh: false, token_type: &[98u8, 69, 97, 82, 101, 82], lifetime: 300, token: &[65u8],
        scopes: &["proxy", "email", "profile", "roles", "openid"], services: &[],
        limited: Some(false), expiry: None,
    };
    let invalid = publication(Observation::Binding { id: &[46u8], purpose: Binding::Inspect });
    let decoded = match invalid {
        Action::CheckToken => Some(token),
        _ => None,
    };
    assert(invalid is NoPair && decoded is None);
    let inspect = publication(Observation::Binding { id: binding_id, purpose: Binding::Inspect });
    let early = match inspect {
        Action::CheckToken => publication(Observation::Binding { id: binding_id, purpose: Binding::Created(Some(token)) }),
        result => result,
    };
    let (samples, short) = match early {
        Action::CheckExpiry => (1usize, publication(Observation::Binding {
            id: binding_id, purpose: Binding::Created(Some(Issued { expiry: Some(true), ..token })),
        })),
        result => (0usize, result),
    };
    assert(inspect is CheckToken);
    assert(early is CheckExpiry);
    assert(samples == 1 && short is Accept);
    let bad = publication(Observation::Binding { id: binding_id, purpose: Binding::Created(Some(Issued { refresh:true, ..token })) });
    let long = publication(Observation::Binding { id: binding_id, purpose: Binding::Created(Some(Issued { lifetime:301, ..token })) });
    let limited = publication(Observation::Binding { id: binding_id, purpose: Binding::Created(Some(Issued { limited:None, ..token })) });
    let duplicate = publication(Observation::Binding { id: binding_id, purpose: Binding::Created(Some(Issued {
        scopes: &["openid", "profile", "email", "roles", "roles"], ..token
    })) });
    proof { reveal_strlit(""); }
    let incomplete = Issued { services: &["valid", ""], ..token };
    assert(incomplete.services@[1]@.len() == 0);
    assert(!usable_token(incomplete));
    let service = publication(Observation::Binding { id: binding_id, purpose: Binding::Created(Some(incomplete)) });
    assert(bad_id is Invalid && bad is Reconcile && long is Reconcile && limited is Reconcile);
    assert(duplicate is Reconcile);
    assert(service is Reconcile);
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
