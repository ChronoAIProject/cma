use cma_auth::renewal_checks::*;
use vstd::prelude::*;

verus! {

pub fn check_lease_step() {
    let r0 = lease_step(LeasePoint::Row { incarnation: false, generation: true, first: false, due: None, tokens: false, had_handle: true, handle: Some(true), lease: Some(Some(true)) });
    assert(r0 is Adopt);
    let r1 = lease_step(LeasePoint::Row { incarnation: true, generation: false, first: false, due: None, tokens: true, had_handle: true, handle: None, lease: Some(Some(true)) });
    assert(r1 is Adopt);
    let r2 = lease_step(LeasePoint::Row { incarnation: true, generation: true, first: false, due: None, tokens: false, had_handle: true, handle: Some(true), lease: Some(Some(true)) });
    assert(r2 is CheckDue);
    let r3 = lease_step(LeasePoint::Row { incarnation: true, generation: true, first: false, due: Some(false), tokens: false, had_handle: true, handle: Some(true), lease: Some(Some(true)) });
    assert(r3 is Adopt);
    let r4 = lease_step(LeasePoint::Row { incarnation: true, generation: true, first: true, due: Some(false), tokens: true, had_handle: true, handle: Some(true), lease: None });
    assert(r4 is Write);
    let r5 = lease_step(LeasePoint::Row { incarnation: true, generation: true, first: true, due: None, tokens: true, had_handle: true, handle: Some(true), lease: Some(None) });
    assert(r5 is CheckExpiry);
    let r6 = lease_step(LeasePoint::Row { incarnation: true, generation: true, first: true, due: None, tokens: true, had_handle: true, handle: Some(false), lease: Some(Some(true)) });
    assert(r6 is Reject);
    let r7 = lease_step(LeasePoint::Row { incarnation: true, generation: true, first: false, due: Some(true), tokens: true, had_handle: true, handle: None, lease: Some(Some(true)) });
    assert(r7 is Reject);
    let r8 = lease_step(LeasePoint::Row { incarnation: true, generation: true, first: false, due: Some(true), tokens: true, had_handle: false, handle: Some(true), lease: Some(Some(true)) });
    assert(r8 is Reject);
    let r9 = lease_step(LeasePoint::Row { incarnation: true, generation: true, first: false, due: Some(true), tokens: true, had_handle: false, handle: None, lease: None });
    assert(r9 is Write);
    let r10 = lease_step(LeasePoint::Row { incarnation: true, generation: true, first: false, due: Some(true), tokens: true, had_handle: true, handle: Some(true), lease: Some(Some(false)) });
    assert(r10 is Write);
    let r11 = lease_step(LeasePoint::Row { incarnation: true, generation: true, first: false, due: Some(true), tokens: true, had_handle: true, handle: Some(true), lease: Some(None) });
    assert(r11 is CheckExpiry);
    let r12 = lease_step(LeasePoint::Row { incarnation: true, generation: true, first: false, due: Some(true), tokens: true, had_handle: true, handle: Some(true), lease: Some(Some(true)) });
    assert(r12 is Wait);
    let r13 = lease_step(LeasePoint::Written { replaced: false });
    assert(r13 is Wait);
    let r14 = lease_step(LeasePoint::Written { replaced: true });
    assert(r14 is Owned);
    let r15 = lease_step(LeasePoint::Row { incarnation: true, generation: true, first: false, due: Some(true), tokens: false, had_handle: true, handle: Some(true), lease: None });
    assert(r15 is Reject); // checks lease_step_rule with renewal_checks_client::check_lease_step in renewal_checks::each_read_precedes_inspection_and_each_claim_requires_a_won_write
}

pub fn check_lease_matches() {
    let r0 = lease_matches(true, true, true);
    assert(r0);
    let r1 = lease_matches(false, true, true);
    assert(!r1);
    let r2 = lease_matches(true, false, true);
    assert(!r2);
    let r3 = lease_matches(true, true, false);
    assert(!r3); // checks lease_matches_rule with renewal_checks_client::check_lease_matches in renewal_checks::release_needs_the_original_generation_incarnation_and_holder
}

pub fn check_custody_step() {
    let r0 = custody_step(CustodyPoint::Selected { token: false });
    assert(r0 is Missing);
    let r1 = custody_step(CustodyPoint::Selected { token: true });
    assert(r1 is Read);
    let r2 = custody_step(CustodyPoint::Missing);
    assert(r2 is Missing);
    let r3 = custody_step(CustodyPoint::Row { owner: false, incarnation: true, generation: true, token: Some((true, true)), exact: true, live: None });
    assert(r3 is Changed);
    let r4 = custody_step(CustodyPoint::Row { owner: true, incarnation: false, generation: true, token: Some((true, true)), exact: true, live: None });
    assert(r4 is Changed);
    let r5 = custody_step(CustodyPoint::Row { owner: true, incarnation: true, generation: false, token: Some((true, true)), exact: true, live: None });
    assert(r5 is Changed);
    let r6 = custody_step(CustodyPoint::Row { owner: true, incarnation: true, generation: true, token: None, exact: true, live: None });
    assert(r6 is Changed);
    let r7 = custody_step(CustodyPoint::Row { owner: true, incarnation: true, generation: true, token: Some((false, true)), exact: true, live: None });
    assert(r7 is Changed);
    let r8 = custody_step(CustodyPoint::Row { owner: true, incarnation: true, generation: true, token: Some((true, false)), exact: true, live: None });
    assert(r8 is CheckExpiry);
    let r9 = custody_step(CustodyPoint::Row { owner: true, incarnation: true, generation: true, token: Some((true, true)), exact: false, live: Some(false) });
    assert(r9 is Changed);
    let r10 = custody_step(CustodyPoint::Row { owner: true, incarnation: true, generation: true, token: Some((true, true)), exact: true, live: Some(true) });
    assert(r10 is Retain);
    let r11 = custody_step(CustodyPoint::Row { owner: true, incarnation: true, generation: true, token: Some((true, false)), exact: false, live: Some(true) });
    assert(r11 is Retain);
    let r12 = custody_step(CustodyPoint::Row { owner: true, incarnation: true, generation: true, token: Some((true, false)), exact: true, live: Some(true) });
    assert(r12 is Changed); // checks custody_step_rule with renewal_checks_client::check_custody_step in renewal_checks::a_live_token_requires_the_original_expiry_only_in_exact_mode
}

pub fn check_multipart_prefix() {
    proof { reveal_with_fuel(media_prefix, 4); }
    let r0 = multipart_prefix(&[109u8, 117, 108, 116, 105, 112, 97, 114, 116, 47]);
    assert(r0);
    let r1 = multipart_prefix(&[109u8, 117, 108, 116, 105, 112, 97, 114, 116]);
    assert(!r1);
    let r2 = multipart_prefix(&[120u8, 109, 117, 108, 116, 105, 112, 97, 114, 116, 47]);
    assert(!r2);
    let r3 = multipart_prefix(&[109u8, 117, 108, 116, 105, 112, 97, 114, 116, 58]);
    assert(!r3);
    let r4 = multipart_prefix(&[32u8]);
    assert(!r4);
    let r5 = multipart_prefix(&[]);
    assert(!r5);
    let r6 = multipart_prefix(&[32u8, 9, 77, 117, 76, 84, 105, 80, 97, 82, 84, 47, 120, 32]);
    assert(r6); // checks multipart_prefix_rule with renewal_checks_client::check_multipart_prefix in renewal_checks::the_media_type_begins_with_the_whole_prefix_after_horizontal_space
}

}
