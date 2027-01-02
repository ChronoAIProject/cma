use cma_operation_runner::fenced_timeout::receiver_composition_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_receiver_confirmation_plan() {
    use ReceiverConfirmationObservation as Read;
    use ReceiverConfirmationPlan as Plan;
    let prepared = receiver_confirmation_plan::<u8,u16,u32>(Read::Prepared(true));
    let ordinary = receiver_confirmation_plan::<u8,u16,u32>(Read::Prepared(false));
    let skip_cache = receiver_confirmation_plan::<u8,u16,u32>(Read::Committed { prepared: true, observed: Ok(Some(7u8)) });
    let check_cache = receiver_confirmation_plan::<u8,u16,u32>(Read::Committed { prepared: false, observed: Ok(Some(11u8)) });
    let cached = receiver_confirmation_plan::<u8,u16,u32>(Read::Initial { committed: 13u8, observed: Ok(Some(17u16)) });
    let cache_miss = receiver_confirmation_plan::<u8,u16,u32>(Read::Initial { committed: 19u8, observed: Ok(None) });
    let fresh = receiver_confirmation_plan::<u8,u16,u32>(Read::Fresh { committed: 23u8, observed: Ok(Some(29u16)) });
    let absent = receiver_confirmation_plan::<u8,u16,u32>(Read::Fresh { committed: 31u8, observed: Ok(None) });
    let unavailable = receiver_confirmation_plan::<u8,u16,u32>(Read::Initial { committed: 37u8, observed: Err(41u32) });
    let missing = receiver_confirmation_plan::<u8,u16,u32>(Read::Committed { prepared: true, observed: Ok(None) });
    assert(prepared is ReadPrepared && ordinary is ReadOrdinary && skip_cache == Plan::ReadFresh(7u8) && check_cache == Plan::ReadInitial(11u8) && cached == Plan::Confirmed(17u16,13u8) && cache_miss == Plan::ReadFresh(19u8) && fresh == Plan::Confirmed(29u16,23u8) && absent is Absent && unavailable == Plan::Failed(41u32) && missing is Absent); // checks receiver_confirmation_plan_result with receiver_composition_client::check_receiver_confirmation_plan in fenced_timeout::receiver_composition::confirmation_preserves_the_exact_cache_fresh_and_absent_paths
}

pub fn check_scoped_receiver_plan(prepared: bool) {
    use ScopedReceiverObservation as Read;
    use ScopedReceiverPlan as Plan;
    let missing = scoped_receiver_plan::<u8,u16,u32>(Read::Scope(None));
    let scope = scoped_receiver_plan::<u8,u16,u32>(Read::Scope(Some(7u8)));
    let confirm = scoped_receiver_plan::<u8,u16,u32>(Read::Prepared { scope: 11u8, prepared });
    let send = scoped_receiver_plan::<u8,u16,u32>(Read::Confirmed { scope: 13u8, prepared, observed: Ok(Some(17u16)) });
    let unavailable = scoped_receiver_plan::<u8,u16,u32>(Read::Confirmed { scope: 19u8, prepared, observed: Err(23u32) });
    let absent = scoped_receiver_plan::<u8,u16,u32>(Read::Confirmed { scope: 29u8, prepared, observed: Ok(None) });
    assert(missing is Absent && scope == Plan::ReadPrepared(7u8) && confirm == (Plan::Confirm { scope: 11u8, bind_placement: prepared }) && send == (Plan::Send { scope: 13u8, receiver: 17u16, arm: prepared }) && unavailable == Plan::Failed(23u32) && absent is Absent); // checks scoped_receiver_plan_result with receiver_composition_client::check_scoped_receiver_plan in fenced_timeout::receiver_composition::scoped_confirmation_binds_and_arms_only_the_prepared_path
}

}
