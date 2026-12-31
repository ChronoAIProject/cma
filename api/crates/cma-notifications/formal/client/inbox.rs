use cma_notifications::{
    inbox::{
        inbox_credential_class, inbox_subject_value, inbox_unread, plan_inbox_item,
        plan_inbox_read_through, plan_inbox_selection, plan_inbox_subject, InboxItem, InboxSubject,
    },
    rules::{Audience, CredentialClass, InboxWatermark, Registration, Visibility},
};
use vstd::prelude::*;

verus! {

pub fn check_inbox_subject() {
    proof { reveal_strlit("alice"); reveal_strlit("bob"); reveal_strlit(""); }
    let browser = plan_inbox_subject("alice", "alice", CredentialClass::PersonBrowser);
    let key = plan_inbox_subject("alice", "alice", CredentialClass::Key);
    let mismatch = plan_inbox_subject("alice", "bob", CredentialClass::Key);
    let empty = plan_inbox_subject("", "", CredentialClass::Key);
    let ghost exact = browser is Some && key is Some
        && inbox_subject_value(browser->Some_0)@ == "alice"@
        && inbox_credential_class(browser->Some_0) is PersonBrowser
        && inbox_subject_value(key->Some_0)@ == "alice"@
        && inbox_credential_class(key->Some_0) is Key
        && mismatch is None && empty is None;
    assert(exact); // checks inbox_subject_result with inbox::check_inbox_subject in inbox_scope_counts_read_and_withdrawal_in_the_recipient_snapshot
}

pub fn check_inbox_subject_value(owner: &InboxSubject<'_>) {
    let returned = owner.subject();
    assert(returned@ == inbox_subject_value(*owner)@); // checks inbox_subject_value_result with inbox::check_inbox_subject_value in inbox_scope_counts_read_and_withdrawal_in_the_recipient_snapshot
}

pub fn check_inbox_credential_class(owner: &InboxSubject<'_>) {
    let returned = owner.class();
    assert(returned == inbox_credential_class(*owner)); // checks inbox_credential_class_result with inbox::check_inbox_credential_class in inbox_scope_counts_read_and_withdrawal_in_the_recipient_snapshot
}

pub fn check_inbox_selection() {
    proof { reveal_strlit("alice"); reveal_strlit("bob"); }
    let owner = plan_inbox_subject("alice", "alice", CredentialClass::Key).unwrap();
    let row = Registration { subject: "alice", first_seen_at: 7 };
    let other = Registration { subject: "bob", first_seen_at: 1 };
    let plan = plan_inbox_selection(owner, Some(row), 200, Some(("alice", 42)));
    let wrong_owner = plan_inbox_selection(owner, Some(row), 200, Some(("bob", 42)));
    let zero = plan_inbox_selection(owner, Some(row), 200, Some(("alice", 0)));
    let no_registration = plan_inbox_selection(owner, Some(other), 200, None);
    let ghost exact = plan is Some
        && plan->Some_0.subject@ == "alice"@ && plan->Some_0.now == 200
        && plan->Some_0.broadcast_since == Some(7) && plan->Some_0.before == Some(42)
        && wrong_owner is None && zero is None
        && no_registration is Some && no_registration->Some_0.broadcast_since is None
        && no_registration->Some_0.before is None;
    assert(exact); // checks inbox_selection_result with inbox::check_inbox_selection in inbox_scope_counts_read_and_withdrawal_in_the_recipient_snapshot
}

pub fn check_inbox_item() {
    proof { reveal_strlit("alice"); reveal_strlit("bob"); reveal_strlit("selected"); reveal_strlit("other"); }
    let owner = plan_inbox_subject("alice", "alice", CredentialClass::Key).unwrap();
    let live = InboxItem {
        id: "selected", position: 17,
        visibility: Visibility { audience: Audience::Direct("alice"), withdrawn: false, expires_at: 900 },
    };
    let withdrawn = InboxItem {
        id: "selected", position: 17,
        visibility: Visibility { audience: Audience::Direct("alice"), withdrawn: true, expires_at: 900 },
    };
    let foreign = InboxItem {
        id: "selected", position: 17,
        visibility: Visibility { audience: Audience::Direct("bob"), withdrawn: false, expires_at: 900 },
    };
    let valid = plan_inbox_item(owner, live, "selected", None, 899);
    let wrong_id = plan_inbox_item(owner, live, "other", None, 899);
    let expired = plan_inbox_item(owner, live, "selected", None, 900);
    let removed = plan_inbox_item(owner, withdrawn, "selected", None, 899);
    let not_owned = plan_inbox_item(owner, foreign, "selected", None, 899);
    let ghost exact = valid is Some && valid->Some_0.id@ == "selected"@
        && valid->Some_0.position == 17 && wrong_id is None && expired is None
        && removed is None && not_owned is None;
    assert(exact); // checks inbox_item_result with inbox::check_inbox_item in inbox_scope_counts_read_and_withdrawal_in_the_recipient_snapshot
}

pub fn check_inbox_read_through() {
    proof { reveal_strlit("alice"); reveal_strlit("bob"); }
    let owner = plan_inbox_subject("alice", "alice", CredentialClass::Key).unwrap();
    let ahead = plan_inbox_read_through(owner, 7, InboxWatermark { subject: "alice", position: 10 }, 12);
    let behind = plan_inbox_read_through(owner, 7, InboxWatermark { subject: "alice", position: 6 }, 12);
    let future = plan_inbox_read_through(owner, 7, InboxWatermark { subject: "alice", position: 13 }, 12);
    let foreign = plan_inbox_read_through(owner, 7, InboxWatermark { subject: "bob", position: 10 }, 12);
    assert(ahead == Some(10) && behind == Some(7) && future is None && foreign is None); // checks inbox_read_through_result with inbox::check_inbox_read_through in inbox_scope_counts_read_and_withdrawal_in_the_recipient_snapshot
}

pub fn check_inbox_unread() {
    let arrived = inbox_unread(12, 13, false);
    let read = inbox_unread(12, 13, true);
    let covered = inbox_unread(12, 12, false);
    assert(arrived && !read && !covered); // checks inbox_unread_result with inbox::check_inbox_unread in inbox_scope_counts_read_and_withdrawal_in_the_recipient_snapshot
}

}
