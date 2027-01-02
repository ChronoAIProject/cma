verus! {

pub open spec fn home_cohort_read_rule(reserve: u32, read: bool) -> bool {
    read == (reserve > 0)
}

pub open spec fn home_room_fence_rule(limit: u32, reserve: u32, public: bool, step: HomeRoomFence) -> bool {
    let effective = if !public { limit as int } else if limit >= reserve {
        limit as int - reserve as int
    } else { 0 };
    match step {
        HomeRoomFence::Full => effective == 0,
        HomeRoomFence::Read(bound) => bound as int == effective && bound > 0,
    }
}

pub open spec fn home_room_read_rule(limit: u32, pending: Result<u64, ()>, read: HomeRoomRead) -> bool {
    match read {
        HomeRoomRead::Full => limit == 0 || (pending matches Ok(pending) && pending >= limit as u64),
        HomeRoomRead::Unreadable => limit > 0 && pending is Err,
        HomeRoomRead::Count(available) => pending matches Ok(pending)
            && pending < limit as u64 && available as int == limit as int - pending as int,
    }
}

pub open spec fn home_room_count_rule(live: u64, available: u64, room: FreshHomeRoom) -> bool {
    match room {
        FreshHomeRoom::Full => live >= available,
        FreshHomeRoom::Available => live < available,
        FreshHomeRoom::Unreadable => false,
    }
}

pub open spec fn home_room_precheck_rule(room: FreshHomeRoom, refusal: Option<CapacityKind>) -> bool {
    refusal == if room is Full { Some(CapacityKind::RetainedHomes) } else { None }
}


pub open spec fn home_precheck_settings_rule(readable: Option<bool>, read: bool) -> bool {
    read == (readable == Some(true))
}

pub open spec fn home_precheck_bound_rule(capacity: FreshHomeCapacity, bound: Option<(u32, u32)>) -> bool {
    match capacity {
        FreshHomeCapacity::Bounded { limit, reserve } => bound == Some((limit, reserve)),
        FreshHomeCapacity::Unlimited | FreshHomeCapacity::Unreadable => bound.is_none(),
    }
}

pub open spec fn home_precheck_activation_rule<E>(activation: HomeActivation<E>, result: Result<bool, E>) -> bool {
    match activation {
        HomeActivation::Readable(active) => result == Ok(active),
        HomeActivation::Unreadable => result == Ok(false),
        HomeActivation::Driver(error) => result == Err(error),
    }
}

}
