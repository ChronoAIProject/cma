verus! {
    pub open spec fn launch_repair_guard_route_rule<G>(
        managed: bool, guard: Option<&G>, result: GuardRoute<'_, G>,
    ) -> bool {
        &&& (result is Provided) <==> (!managed && guard is None)
        &&& (result is Read) <==> (managed && guard is Some)
        &&& match result {
            GuardRoute::Read(retained) => guard == Some(retained),
            _ => true,
        }
        &&& (result is Refused) <==> (managed == (guard is None))
    }

    pub open spec fn launch_repair_guard_status_rule(status: Option<&str>, result: bool) -> bool {
        result <==> (status matches Some(value) && value@ == "guard_pending"@)
    }

    pub open spec fn launch_repair_missing_field_rule<T>(fields: &[Option<&T>; 9], result: Option<usize>) -> bool {
        match result {
            None => forall |i: int| 0 <= i < 9 ==> (#[trigger] fields@[i]) is Some,
            Some(index) => index < 9 && fields@[index as int] is None
                && forall |i: int| 0 <= i < index ==> (#[trigger] fields@[i]) is Some,
        }
    }

    pub open spec fn launch_repair_parent_matches_rule(issued: [bool; 9], cleared: [bool; 4], result: bool) -> bool {
        result <==> (issued@[0] && issued@[1] && issued@[2] && issued@[3] && issued@[4]
            && issued@[5] && issued@[6] && issued@[7] && issued@[8]
            && cleared@[0] && cleared@[1] && cleared@[2] && cleared@[3])
    }
}
