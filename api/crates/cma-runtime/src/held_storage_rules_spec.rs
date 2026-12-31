verus! {
    use crate::enforcement::same_bytes;

    pub open spec fn held_file_rule(mode: u32, links: u64, owner: u32, effective: u32, allowed: bool) -> bool {
        allowed <==> mode & 0o170077 == 0o100000 && links == 1 && owner == effective
    }

    pub open spec fn allocated_reserve_rule(length: u64, blocks: u64, required: u64, present: bool) -> bool {
        present <==> length == required && required as int <= blocks as int * 512 <= u64::MAX
    }

    pub open spec fn file_offset_rule(signed: i64, offset: Option<u64>) -> bool {
        &&& (offset is Some <==> signed >= 0)
        &&& (offset is Some ==> offset.unwrap() as int == signed)
    }

    pub open spec fn transfer_window_rule(length: i32, offset: i64, window: Option<(usize, u64)>) -> bool {
        &&& (window is Some <==> length >= 0 && offset >= 0)
        &&& (window is Some ==> window.unwrap().0 as int == length && window.unwrap().1 as int == offset)
    }

    pub open spec fn read_step_rule(observed: Result<usize, Option<i32>>, interrupted: i32, step: ReadStep) -> bool {
        &&& (step is ZeroFill <==> observed == Ok(0usize))
        &&& (step is Advance <==> observed is Ok && observed.unwrap() > 0)
        &&& (step matches ReadStep::Advance(count) ==> observed == Ok(count))
        &&& (step is Retry <==> observed == Err(Some(interrupted)))
        &&& (step is Refuse <==> observed is Err && observed != Err(Some(interrupted)))
    }

    pub open spec fn signed_file_size_rule(length: Option<u64>, size: Option<i64>) -> bool {
        &&& (size is Some <==> length is Some)
        &&& (size is Some ==> (
            if length.unwrap() <= i64::MAX as u64 {
                size.unwrap() as int == length.unwrap() as int
            } else {
                size.unwrap() as int == length.unwrap() as int - (u64::MAX as int + 1)
            }
        ))
    }

    pub open spec fn file_control_rule(operation: i32, command: FileControl) -> bool {
        &&& (command is LockState <==> operation == 1)
        &&& (command is HasMoved <==> operation == 20)
        &&& (command is Unsupported <==> operation != 1 && operation != 20)
    }

    pub open spec fn sync_directory_rule(name: Seq<u8>, needed: bool) -> bool {
        needed <==> same_bytes(name, b"ledger.sqlite3-journal"@)
    }

    pub open spec fn same_file_rule(original: (u64, u64), current: (u64, u64), same: bool) -> bool {
        same <==> original == current
    }

    pub open spec fn reserved_in_memory_rule(level: i32, held: bool) -> bool {
        held <==> level > 1
    }

    pub open spec fn observed_reserved_rule(status: i32, kind: i16, unlocked: i16, held: Option<i32>) -> bool {
        &&& (held is None <==> status != 0)
        &&& (held == Some(0i32) <==> status == 0 && kind == unlocked)
        &&& (held == Some(1i32) <==> status == 0 && kind != unlocked)
    }

    pub open spec fn lock_plan_rule(current: i32, requested: i32, plan: LockPlan) -> bool {
        let pending_read = ByteRange { mode: RangeMode::Read, start: 1_073_741_824, length: 1 };
        let pending_write = ByteRange { mode: RangeMode::Write, ..pending_read };
        let pending_clear = ByteRange { mode: RangeMode::Unlock, ..pending_read };
        let shared_read = ByteRange { mode: RangeMode::Read, start: 1_073_741_826, length: 510 };
        let shared_write = ByteRange { mode: RangeMode::Write, ..shared_read };
        let reserved = ByteRange { mode: RangeMode::Write, start: 1_073_741_825, length: 1 };
        &&& (plan == LockPlan::Keep <==> requested <= current)
        &&& (plan == LockPlan::Shared(pending_read, shared_read, pending_clear) <==> current < requested == 1)
        &&& (plan == LockPlan::Reserved(reserved) <==> current < requested == 2)
        &&& (plan == LockPlan::Exclusive(pending_write, shared_write) <==> current < requested == 4)
        &&& (plan == LockPlan::Refuse <==> current < requested && requested != 1 && requested != 2 && requested != 4)
    }

    pub open spec fn unlock_plan_rule(requested: i32, plan: UnlockPlan) -> bool {
        let clear = ByteRange { mode: RangeMode::Unlock, start: 1_073_741_824, length: 512 };
        let shared = ByteRange { mode: RangeMode::Read, start: 1_073_741_826, length: 510 };
        &&& (plan == UnlockPlan::All(clear) <==> requested == 0)
        &&& (plan == UnlockPlan::Downgrade(shared, ByteRange { length: 2, ..clear }) <==> requested == 1)
        &&& (plan is Refuse <==> requested != 0 && requested != 1)
    }

    pub open spec fn sqlite_status_precedence_rule(operation: i32, cleanup: i32, result: i32) -> bool {
        &&& (cleanup != 0 ==> result == cleanup)
        &&& (cleanup == 0 ==> result == operation)
    }

    pub open spec fn retained_lock_level_rule(status: i32, prior: i32, requested: i32, level: i32) -> bool {
        &&& (status == 0 ==> level == requested)
        &&& (status != 0 ==> level == prior)
    }

    pub open spec fn range_result_rule(status: i32, errno: Option<i32>, again: i32, access: i32, result: RangeResult) -> bool {
        let contention = errno == Some(again) || errno == Some(access);
        &&& (result is Set <==> status == 0)
        &&& (result is Busy <==> status != 0 && contention)
        &&& (result is Failed <==> status != 0 && !contention)
    }

    pub open spec fn reserve_release_rule(plan: (&[u8], [ReserveStep; 2])) -> bool {
        plan.0@ == b"emergency.reserve\0"@ && plan.1@ == seq![ReserveStep::Truncate(0), ReserveStep::Sync]
    }
}
