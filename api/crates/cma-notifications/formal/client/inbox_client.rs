use cma_notifications::{
    inbox::{
        automatic_inbox_id_allowed, plan_page_token_fields,
        plan_commit_checkpoint, plan_commit_stream_start, CommitStreamStart,
        assigned_personal_number, falls_after, inbox_token_length_allowed, observed_inbox_position, plan_commit_order, plan_inbox_page_snapshot, plan_inbox_read_all, plan_inbox_read_all_write, plan_personal_allocation, InboxPositions, InboxSnapshot,
        inbox_credential_class, inbox_subject_value, inbox_unread, plan_inbox_item,
        plan_inbox_read_through, plan_inbox_selection, plan_inbox_subject, InboxItem, InboxSubject, NoticeCommitOrder,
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


pub fn check_inbox_read_all() {
    proof { reveal_strlit("alice"); reveal_strlit("bob"); }
    let owner = plan_inbox_subject("alice", "alice", CredentialClass::Key).unwrap();
    let prior = InboxPositions { administrator: 8, personal: 2 };
    let committed = InboxPositions { administrator: 13, personal: 7 };
    let request = InboxSnapshot { subject: "alice", positions: InboxPositions { administrator: 6, personal: 5 } };
    let future = InboxSnapshot { subject: "alice", positions: InboxPositions { administrator: 10, personal: 8 } };
    let foreign = InboxSnapshot { subject: "bob", positions: request.positions };
    let advanced = plan_inbox_read_all(owner, prior, request, committed);
    let out_of_range = plan_inbox_read_all(owner, prior, future, committed);
    let wrong_owner = plan_inbox_read_all(owner, prior, foreign, committed);
    let too_high = InboxPositions { administrator: 14, personal: 2 };
    let corrupt_prior = plan_inbox_read_all(owner, too_high, request, committed);
    assert(advanced == Some(InboxPositions { administrator: 8, personal: 5 }) && out_of_range is None && wrong_owner is None && corrupt_prior is None); // checks inbox_read_all_result with inbox::check_inbox_read_all in automatic_arrival_after_page_remains_unread
}

pub fn check_inbox_read_all_write() {
    proof {
        reveal_strlit("alice");
        reveal_strlit("read_through"); reveal_strlit("position");
        reveal_strlit("personal_read_through"); reveal_strlit("personal_number");
    }
    let owner = plan_inbox_subject("alice", "alice", CredentialClass::Key).unwrap();
    let through = InboxPositions { administrator: 10, personal: 3 };
    let plan = plan_inbox_read_all_write(owner, through);
    let too_high = InboxPositions { administrator: 10, personal: i64::MAX as u64 + 1 };
    let overflow = plan_inbox_read_all_write(owner, too_high);
    let ghost exact = plan is Some && plan->Some_0.subject@ == "alice"@
        && plan->Some_0.streams@[0].through_field@ == "read_through"@
        && plan->Some_0.streams@[0].sparse_field@ == "position"@
        && plan->Some_0.streams@[0].through == 10
        && plan->Some_0.streams@[1].through_field@ == "personal_read_through"@
        && plan->Some_0.streams@[1].sparse_field@ == "personal_number"@
        && plan->Some_0.streams@[1].through == 3
        && overflow is None;
    assert(exact); // checks inbox_read_all_write_result with inbox::check_inbox_read_all_write in read_all_prunes_sparse_marks_only_in_their_respective_streams
}

pub fn check_inbox_page_snapshot() {
    proof { reveal_strlit("alice"); reveal_strlit("bob"); }
    let owner = plan_inbox_subject("alice", "alice", CredentialClass::Key).unwrap();
    let current = InboxPositions { administrator: 12, personal: 4 };
    let prior = InboxPositions { administrator: 11, personal: 1 };
    let start = plan_inbox_page_snapshot(owner, current, None);
    let continue_from = plan_inbox_page_snapshot(owner, current, Some(InboxSnapshot { subject: "alice", positions: prior }));
    let foreign = plan_inbox_page_snapshot(owner, current, Some(InboxSnapshot { subject: "bob", positions: prior }));
    assert(start == Some(current) && continue_from == Some(prior) && foreign is None); // checks inbox_page_snapshot_result with inbox::check_inbox_page_snapshot in automatic_arrival_after_page_remains_unread
}

pub fn check_personal_allocation() {
    proof { reveal_strlit("alice"); reveal_strlit("personal_allocator"); reveal_strlit("personal_number"); }
    let new_notice = plan_personal_allocation("alice", true);
    let replay = plan_personal_allocation("alice", false);
    let ghost exact = new_notice is Some && new_notice->Some_0.subject@ == "alice"@
        && new_notice->Some_0.key@ == "personal_allocator"@
        && new_notice->Some_0.field@ == "personal_number"@
        && new_notice->Some_0.increment == 1 && replay is None;
    assert(exact); // checks personal_allocation_result with inbox::check_personal_allocation in automatic_arrival_after_page_remains_unread
}

pub fn check_assigned_personal_number() {
    proof { reveal_strlit("alice"); reveal_strlit("bob"); }
    let first = assigned_personal_number("alice", None);
    let successor = assigned_personal_number("alice", Some(("alice", i64::MAX - 1)));
    let foreign = assigned_personal_number("alice", Some(("bob", 3)));
    let overflow = assigned_personal_number("alice", Some(("alice", i64::MAX)));
    let corrupt = assigned_personal_number("alice", Some(("alice", 0)));
    assert(first == Some(1) && successor == Some(i64::MAX) && foreign is None && overflow is None && corrupt is None); // checks assigned_personal_number_result with inbox::check_assigned_personal_number in automatic_arrival_after_page_remains_unread
}

pub fn check_commit_order() {
    let first = plan_commit_order(true, Some(45_u64), Some((91, 4)));
    let missing_stamp = plan_commit_order(true, Some(45_u64), None);
    let no_insert = plan_commit_order(false, Some(45_u64), Some((91, 4)));
    let ghost exact = first is Some && first->Some_0.id == 45
        && first->Some_0.seconds == 91 && first->Some_0.increment == 4
        && missing_stamp is None && no_insert is None;
    assert(exact); // checks notice_commit_order_result with inbox::check_commit_order in automatic_arrival_after_page_remains_unread
}


pub fn check_inbox_continuation() {
    use cma_types::content_digest::order::first_difference;
    proof {
        reveal(cma_types::content_digest::order::lex_less);
        reveal(cma_types::content_digest::order::first_difference);
        reveal(cma_types::content_digest::order::symbol);
    }
    let earlier = [255u8];
    let first = [97u8];
    let prefix = [97u8, 0u8];
    let last = [98u8];
    let cursor = NoticeCommitOrder { seconds: 19, increment: 7, id: &first[..] };
    let old_seconds = NoticeCommitOrder { seconds: 18, increment: 9, id: &earlier[..] };
    let old_increment = NoticeCommitOrder { seconds: 19, increment: 6, id: &earlier[..] };
    let new_seconds = NoticeCommitOrder { seconds: 20, increment: 0, id: &first[..] };
    let new_increment = NoticeCommitOrder { seconds: 19, increment: 8, id: &first[..] };
    let later_id = NoticeCommitOrder { seconds: 19, increment: 7, id: &last[..] };
    let longer_id = NoticeCommitOrder { seconds: 19, increment: 7, id: &prefix[..] };
    let seconds_ok = falls_after(&old_seconds, &cursor);
    let increment_ok = falls_after(&old_increment, &cursor);
    let future_seconds = falls_after(&new_seconds, &cursor);
    let future_increment = falls_after(&new_increment, &cursor);
    let equal = falls_after(&cursor, &cursor);
    let byte_ok = falls_after(&cursor, &later_id);
    let prefix_ok = falls_after(&cursor, &longer_id);
    proof {
        assert(first_difference(cursor.id@, later_id.id@, 0));
        assert(first_difference(cursor.id@, longer_id.id@, 1));
    }
    assert(seconds_ok && increment_ok && !future_seconds && !future_increment && !equal && byte_ok && prefix_ok); // checks inbox_continuation_result with inbox::check_inbox_continuation in notification_order_uses_mongo_commit_time_across_transactions
}


pub fn check_observed_inbox_position() {
    let initial = observed_inbox_position(None);
    let valid = observed_inbox_position(Some(i64::MAX));
    let invalid = observed_inbox_position(Some(-1));
    assert(initial == Some(0) && valid == Some(i64::MAX as u64) && invalid is None); // checks observed_inbox_position_result with inbox::check_observed_inbox_position in inbox_scope_counts_read_and_withdrawal_in_the_recipient_snapshot
}

pub fn check_inbox_token_length() {
    let allowed = inbox_token_length_allowed(4096);
    let refused = inbox_token_length_allowed(4097);
    assert(allowed && !refused); // checks inbox_token_length_result with inbox::check_inbox_token_length in automatic_arrival_after_page_remains_unread
}


pub fn check_inbox_page_token_fields() {
    proof { reveal_strlit("alice"); }
    let snapshot = InboxSnapshot { subject: "alice", positions: InboxPositions { administrator: 10, personal: 3 } };
    let fields = plan_page_token_fields(snapshot, 44u64);
    assert(fields.subject@ == "alice"@ && fields.administrator == 10 && fields.personal == 3 && fields.before == 44); // checks inbox_page_token_fields_result with inbox::check_inbox_page_token_fields in automatic_arrival_after_page_remains_unread
}

pub fn check_automatic_inbox_id() {
    proof { reveal_strlit("automatic.test"); reveal_strlit("automatic.other"); }
    let valid = automatic_inbox_id_allowed(2048, "automatic.test", Some("automatic.test"));
    let too_long = automatic_inbox_id_allowed(2049, "automatic.test", None);
    let different = automatic_inbox_id_allowed(20, "automatic.test", Some("automatic.other"));
    assert(valid && !too_long && !different); // checks automatic_inbox_id_result with inbox::check_automatic_inbox_id in automatic_arrival_after_page_remains_unread
}


pub fn check_commit_checkpoint() {
    proof {
        reveal_strlit("notification commit history has no retained start boundary");
        reveal_strlit("MongoDB did not return a notification start time");
    }
    let empty = plan_commit_checkpoint(false, false, Some(11u64));
    let prior = plan_commit_checkpoint(true, true, Some(17u64));
    let missing = plan_commit_checkpoint(true, false, Some(9u64));
    let no_time = plan_commit_checkpoint(false, false, None::<u64>);
    let ghost exact = empty == Ok(11) && prior == Ok(17)
        && missing is Err && missing->Err_0@ == "notification commit history has no retained start boundary"@
        && no_time is Err && no_time->Err_0@ == "MongoDB did not return a notification start time"@;
    assert(exact); // checks commit_checkpoint_result with inbox::check_commit_checkpoint in notification_order_uses_mongo_commit_time_across_transactions
}

pub fn check_commit_stream_start() {
    let initial = plan_commit_stream_start(8u64, None::<u64>);
    let resume = plan_commit_stream_start(8u64, Some(42u64));
    assert(initial == CommitStreamStart::From(8) && resume == CommitStreamStart::Resume(42)); // checks commit_stream_start_result with inbox::check_commit_stream_start in notification_order_uses_mongo_commit_time_across_transactions
}

}
