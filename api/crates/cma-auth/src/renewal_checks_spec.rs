verus! {

pub open spec fn lease_step_rule(point: LeasePoint, result: LeaseStep) -> bool {
    match point {
        LeasePoint::Row { incarnation, generation, first, due, tokens, had_handle, handle, lease } => {
            let current = incarnation && generation;
            let inspect = current && (first || (due.is_some() && due.unwrap()));
            let same = tokens && (if had_handle { handle.is_some() && handle.unwrap() } else { handle.is_none() });
            &&& result is Adopt <==> !current || (!first && due.is_some() && !due.unwrap())
            &&& result is CheckDue <==> current && !first && due.is_none()
            &&& result is Reject <==> inspect && !same
            &&& result is CheckExpiry <==> inspect && same && lease.is_some() && lease.unwrap().is_none()
            &&& result is Wait <==> inspect && same && lease.is_some() && lease.unwrap().is_some() && lease.unwrap().unwrap()
            &&& result is Write <==> inspect && same && (lease.is_none() || (lease.unwrap().is_some() && !lease.unwrap().unwrap()))
        }
        LeasePoint::Written { replaced } => {
            &&& result is Owned <==> replaced
            &&& result is Wait <==> !replaced
        }
    }
}

pub open spec fn lease_matches_rule(
    incarnation: bool, generation: bool, holder: bool, result: bool,
) -> bool {
    result <==> incarnation && generation && holder
}

pub open spec fn custody_step_rule(point: CustodyPoint, result: CustodyStep) -> bool {
    match point {
        CustodyPoint::Selected { token } => {
            &&& result is Read <==> token
            &&& result is Missing <==> !token
        }
        CustodyPoint::Missing => result is Missing,
        CustodyPoint::Row { owner, incarnation, generation, token, exact, live } => {
            let same = owner && incarnation && generation && token.is_some() && token.unwrap().0;
            let keep = same && live.is_some() && live.unwrap() && (!exact || token.unwrap().1);
            &&& result is CheckExpiry <==> same && live.is_none()
            &&& result is Retain <==> keep
            &&& result is Changed <==> !keep && (!same || live.is_some())
        }
    }
}

pub open spec fn media_prefix(s: Seq<u8>, i: int) -> bool
    decreases s.len() - i,
{
    0 <= i < s.len() && (if s[i] == 32 || s[i] == 9 {
        media_prefix(s, i + 1)
    } else {
        &&& i + 10 <= s.len()
        &&& s[i] == b'M' || s[i] == b'm'
        &&& s[i+1] == b'U' || s[i+1] == b'u'
        &&& s[i+2] == b'L' || s[i+2] == b'l'
        &&& s[i+3] == b'T' || s[i+3] == b't'
        &&& s[i+4] == b'I' || s[i+4] == b'i'
        &&& s[i+5] == b'P' || s[i+5] == b'p'
        &&& s[i+6] == b'A' || s[i+6] == b'a'
        &&& s[i+7] == b'R' || s[i+7] == b'r'
        &&& s[i+8] == b'T' || s[i+8] == b't'
        &&& s[i+9] == b'/'
    })
}

pub open spec fn multipart_prefix_rule(bytes: &[u8], result: bool) -> bool {
    result <==> media_prefix(bytes@, 0)
}

}
