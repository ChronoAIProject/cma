verus! {
    pub open spec fn reservation_preflight_rule(result: (Preflight,Preflight,Preflight)) -> bool {
        let (first, second, last) = result;
        first == Preflight::RequireNonChannel && second == Preflight::Validate && last == Preflight::RequireCurrentAuthority
    }
    pub open spec fn reservation_wake_rule(created: bool, result: bool) -> bool {
        !result <==> !created
    }
    pub open spec fn reservation_path_rule(message: bool, result: ReservationPath) -> bool {
        match result {
            ReservationPath::LockPlatformThenReserve => message,
            ReservationPath::Reserve => !message,
        }
    }
}
