use crate::custody::{custody_fence, custody_refusal_label, custody_remaining, provider_write_custody};
use crate::lease_custody;

verus! {

pub open spec fn authority_observation_rule<E>(
    read: Result<Option<(&WarmPoolTarget, u64)>, &E>,
    lease: &PoolOpLease,
    now_ms: i64,
    result: AuthorityFacts,
) -> bool {
    match read {
        Err(_) => result.refusal == Some(Refusal::ReadFailed)
            && result.current_fence.is_none()
            && result.remaining_ms.is_none(),
        Ok(None) => result.refusal == Some(Refusal::TargetAbsent)
            && result.current_fence.is_none()
            && result.remaining_ms.is_none(),
        Ok(Some((target, last_fence))) => {
            let decision = match result.refusal {
                None => Ok(()),
                Some(refusal) => Err(refusal),
            };
            let held = match target.op_lease {
                None => None,
                Some(lease) => Some(&lease),
            };
            &&& provider_write_custody(Some((target, last_fence)), lease, now_ms, decision)
            &&& (result.current_fence matches Some(fence) && custody_fence(last_fence, held, fence))
            &&& (match target.op_lease {
                None => result.remaining_ms.is_none(),
                Some(lease) => result.remaining_ms matches Some(remaining)
                    && custody_remaining(lease_custody(&lease).1, now_ms, remaining),
            })
        },
    }
}

pub open spec fn authority_read_payload_rule<R, E>(
    read: Result<Option<R>, E>, result: (Option<R>, Option<E>),
) -> bool {
    &&& (result.1.is_some() <==> read.is_err())
    &&& (result.0.is_some() <==> (read matches Ok(record) && record.is_some()))
    &&& (result.1 matches Some(error) ==> read == Err(error))
    &&& (read matches Ok(record) ==> result.0 == record)
}

pub open spec fn authority_refusal_rule<R, E, S>(
    before: Authority<R, E, S>, fallback: Refusal, after: Authority<R, E, S>,
) -> bool {
    &&& after.refusal == Some(before.refusal.unwrap_or(fallback))
    &&& after.record == before.record
    &&& after.error == before.error
    &&& after.source@ == before.source@
    &&& after.current_fence == before.current_fence
    &&& after.remaining_ms == before.remaining_ms
    &&& after.read_at == before.read_at
}

pub open spec fn authority_verdict_rule(refusal: Option<Refusal>, label: &str) -> bool {
    &&& (refusal.is_none() <==> label@ == "held"@)
    &&& (refusal matches Some(reason) ==> custody_refusal_label(reason, label))
}

}
