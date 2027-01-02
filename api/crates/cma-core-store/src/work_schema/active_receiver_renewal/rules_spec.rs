verus! {

pub open spec fn receiver_epoch_rule(requested: u64, epoch: ReceiverEpoch) -> bool {
    &&& (epoch is Unowned <==> requested == 0)
    &&& (epoch is OutOfRange <==> requested > i64::MAX as u64)
    &&& (epoch matches ReceiverEpoch::Stored(value) ==> value as int == requested as int)
}

pub open spec fn receiver_deadline_rule(server_now: i64, deadline: Option<i64>) -> bool {
    let target = server_now as int + 3_000;
    &&& (deadline is Some <==> target <= i64::MAX)
    &&& (deadline matches Some(value) ==> value as int == target)
}

pub open spec fn receiver_write_rule(write: ReceiverWrite, renewal: ReceiverRenewal) -> bool {
    &&& (renewal is Applied <==> write matches ReceiverWrite::Matched(1))
    &&& (renewal is ReadBack <==> (write matches ReceiverWrite::Failed(failure)
        && !(failure is WriteError || failure is CommandError || failure is NoServerSelected)))
}

pub open spec fn receiver_readback_rule(
    epoch: u64, fence: u64, previous: i64, requested: i64,
    observed_epoch: u64, observed_fence: u64, expiry: i64, valid: bool,
) -> bool {
    valid <==> (
        (observed_epoch, observed_fence) == (epoch, fence)
        && expiry as int >= requested as int
        && expiry as int >= previous as int + 1
    )
}

pub open spec fn receiver_revision_rule(
    credential_delivery: bool, fields: Option<(&'static str, &'static str)>,
) -> bool {
    &&& (fields is Some <==> credential_delivery)
    &&& (fields matches Some((received, current)) ==>
        received@ == "$active_credential_receiver.revision"@ && current@ == "$revision"@)
}

pub open spec fn expiry_term(term: ExpiryTerm, stored: int, now: int) -> int {
    match term {
        ExpiryTerm::Stored => stored,
        ExpiryTerm::Requested(requested) => requested as int,
        ExpiryTerm::ServerNowPlus(interval) => now + interval as int,
    }
}

pub open spec fn later(left: int, right: int) -> int {
    if left < right { right } else { left }
}

pub open spec fn latest_expiry(terms: (ExpiryTerm, ExpiryTerm, ExpiryTerm), stored: int, now: int) -> int {
    later(later(expiry_term(terms.0, stored, now), expiry_term(terms.1, stored, now)), expiry_term(terms.2, stored, now))
}

pub open spec fn receiver_expiry_rule(requested: i64, terms: (ExpiryTerm, ExpiryTerm, ExpiryTerm)) -> bool {
    forall |stored: int, now: int| #[trigger] latest_expiry(terms, stored, now) == later(later(stored, requested as int), now + 3_000)
}

}
