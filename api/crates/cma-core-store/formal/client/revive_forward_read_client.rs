use cma_core_store::retained_provider_readback::revive_forward_companions::{
    forward_revive_read, ForwardReviveFence, ForwardReviveRead, ForwardReviveReadNext,
};
use cma_operation_runner::fenced_timeout::Confirmed;
use vstd::prelude::*;

verus! {

pub fn forward_read_passes_the_current_row_and_replays_only_the_qualified_row() {
    let row: u8 = 3;
    let present = ForwardReviveRead::Phase(Some(row));
    let missing = ForwardReviveRead::<u8>::Phase(None);
    let current_fence = ForwardReviveRead::<u8>::MissFence(ForwardReviveFence::Current);
    let stale_fence = ForwardReviveRead::<u8>::MissFence(ForwardReviveFence::Stale);
    let superseded_fence = ForwardReviveRead::<u8>::MissFence(ForwardReviveFence::Superseded);
    let qualified = ForwardReviveRead::<u8>::Replay(true);
    let unqualified = ForwardReviveRead::<u8>::Replay(false);
    proof {
        assert(row == 3u8);
        assert(present == ForwardReviveRead::Phase(Some(3u8)));
        assert(missing == ForwardReviveRead::<u8>::Phase(None));
        assert(current_fence == ForwardReviveRead::MissFence(ForwardReviveFence::Current));
        assert(stale_fence == ForwardReviveRead::MissFence(ForwardReviveFence::Stale));
        assert(superseded_fence == ForwardReviveRead::MissFence(ForwardReviveFence::Superseded));
        assert(qualified == ForwardReviveRead::Replay(true));
        assert(unqualified == ForwardReviveRead::Replay(false));
    }
    let kept = forward_revive_read(present);
    let fence = forward_revive_read(missing);
    let replay = forward_revive_read(current_fence);
    let stale = forward_revive_read(stale_fence);
    let superseded = forward_revive_read(superseded_fence);
    let accepted = forward_revive_read(qualified);
    let rejected = forward_revive_read(unqualified);
    let ghost exact = kept == ForwardReviveReadNext::Current(3u8)
        && fence == ForwardReviveReadNext::CheckFence
        && replay == ForwardReviveReadNext::ReadReplay
        && stale == ForwardReviveReadNext::Return(Confirmed::StaleFence)
        && superseded == ForwardReviveReadNext::Return(Confirmed::Superseded)
        && accepted == ForwardReviveReadNext::Return(Confirmed::Replayed(()))
        && rejected == ForwardReviveReadNext::Return(Confirmed::Superseded);
    assert(exact); // checks forward_revive_read_result with revive_forward_read_client::forward_read_passes_the_current_row_and_replays_only_the_qualified_row in boundary::revive_forward_companions::forward_miss_checks_the_fence_before_replay
}

}
