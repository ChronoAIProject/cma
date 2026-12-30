verus! {
pub open spec fn first_dot(s: Seq<u8>, d: int) -> bool {
    &&& 0 <= d <= s.len()
    &&& d < s.len() ==> s[d] == 46
    &&& forall|i: int| 0 <= i < d ==> s[i] != 46
}

pub open spec fn marker(b: u8) -> bool {
    b == 90 || b == 122 || b == 43 || b == 45
}

pub open spec fn first_zone(s: Seq<u8>, d: int, z: int) -> bool {
    &&& d < z <= s.len()
    &&& z < s.len() ==> marker(s[z])
    &&& forall|i: int| d < i < z ==> !marker(#[trigger] s[i])
}

pub open spec fn significant(s: Seq<u8>, start:int, z:int, e:int) -> bool {
    &&& start <= e <= z
    &&& e == start || s[e-1] != 48
    &&& forall|i:int| e <= i < z ==> s[i] == 48
}

pub open spec fn tail_of(s: Seq<u8>, t: Seq<u8>) -> bool {
    forall|d: int| #[trigger] first_dot(s, d) ==> (
        if d + 10 >= s.len() { t.len() == 0 } else {
            forall|z: int| #[trigger] first_zone(s,d,z) ==> (
                if z <= d + 10 { t.len() == 0 } else {
                    forall|e: int| #[trigger] significant(s,d+10,z,e) ==> t == s.subrange(d+10,e)
                })
        })
}

pub open spec fn parsed_bound(ns: Option<i128>, s: Seq<u8>, b: Bound) -> bool {
    match b {
        Bound::Invalid => ns.is_none(),
        Bound::Missing => false,
        Bound::Parsed(n,t) => ns == Some(n) && tail_of(s,t@),
    }
}

pub open spec fn ceiling(n: i128, ms: i128) -> bool {
    (ms - 1) * 1000000 < n <= ms * 1000000
}

pub open spec fn earlier_tail(a: Seq<u8>, b: Seq<u8>, r: bool) -> bool {
    let prefix = a.len() < b.len() && (forall|j: int| 0 <= j < a.len() ==> a[j] == b[j]);
    let smaller = exists|i: int| 0 <= i < a.len() && i < b.len() && a[i] < b[i] &&
        (forall|j:int| 0 <= j < i ==> a[j] == b[j]);
    r == (prefix || smaller)
}

pub open spec fn rounded(n: i128, tail: Seq<u8>) -> int {
    (n + (if tail.len() > 0 { 1int } else { 0 }) + 999999) / 1000000
}

pub open spec fn projection(b: Bound) -> Result<Option<i64>, TimeError> {
    match b {
        Bound::Invalid => Err(TimeError::Format),
        Bound::Missing => Ok(None),
        Bound::Parsed(n,t) => {
            let ms = rounded(n, t@);
            if i64::MIN <= ms <= i64::MAX { Ok(Some(ms as i64)) } else { Err(TimeError::Format) }
        },
    }
}

pub open spec fn milliseconds(b: Bound, r: Result<Option<i64>, TimeError>) -> bool {
    r == projection(b)
}

pub open spec fn ordered_bounds(a: Bound, b: Bound, r: Bounds) -> bool {
    let ordered = match (a,b) {
        (Bound::Parsed(x,s), Bound::Parsed(y,t)) => x < y || (x == y && earlier_tail(s@,t@,true)),
        _ => true,
    };
    if a is Invalid || b is Invalid {
        r == Err::<(Option<i64>,Option<i64>),TimeError>(TimeError::Format)
    } else if !ordered {
        r == Err::<(Option<i64>,Option<i64>),TimeError>(TimeError::Order)
    } else {
        match (projection(a),projection(b)) {
            (Ok(l),Ok(h)) => r == Ok::<_,TimeError>((l,h)),
            _ => r == Err::<(Option<i64>,Option<i64>),TimeError>(TimeError::Format),
        }
    }
}
}

verus! {
pub open spec fn whole_days(sec: u64, nano: u32, r: Option<u32>) -> bool {
    match r {
        Some(d) => d > 0 && nano == 0 && sec == 86400 * d <= i64::MAX,
        None => nano != 0 || sec == 0 || sec % 86400 != 0 || sec / 86400 > 4294967295,
    }
}

pub open spec fn retained(days: Option<u32>, cutoff: Option<i128>, b: Bounds, r: Option<(u32,bool)>) -> bool {
    match (days,cutoff,b) {
        (Some(d),Some(n),Ok((l,h))) => {
            let c = (n + 999999) / 1000000;
            let older = (l.is_some() && l->Some_0 < c) || (h.is_some() && h->Some_0 <= c);
            r == Some((d,older))
        },
        _ => r.is_none(),
    }
}

// Split the cursor at its first colon. The signed decimal prefix must fit i64.
pub open spec fn sign_end(s: Seq<u8>) -> int { if s[0] == 43 || s[0] == 45 { 1 } else { 0 } }
pub open spec fn max_magnitude(s: Seq<u8>) -> int { if s[0] == 45 { 9223372036854775808 } else { 9223372036854775807 } }
pub open spec fn decimal_value(s: Seq<u8>, start: int, end: int) -> int
    decreases end - start
{
    if end <= start { 0 }
    else { 10 * decimal_value(s, start, end - 1) + s[end - 1] - 48 }
}
pub open spec fn all_digits(s: Seq<u8>, start: int, end: int) -> bool {
    forall |j: int| start <= j < end ==> 48 <= #[trigger] s[j] <= 57
}
pub open spec fn first_colon(s: Seq<u8>, sep: int) -> bool {
    &&& 0 <= sep <= s.len()
    &&& sep < s.len() ==> s[sep] == 58
    &&& forall|j:int| 0 <= j < sep ==> #[trigger] s[j] != 58
}
pub open spec fn valid_cursor(s: Seq<u8>, r: bool) -> bool {
    r == (3 <= s.len() <= 256 && exists|sep: int| {
        &&& #[trigger] first_colon(s, sep)
        &&& sign_end(s) < sep && sep + 1 < s.len()
        &&& all_digits(s, sign_end(s), sep)
        &&& decimal_value(s, sign_end(s), sep) <= max_magnitude(s)
    })
}
pub open spec fn query_result(requests: bool, actor: Option<Text>, limit: u32,
    cursor: Option<&[u8]>, times: Result<(),TimeError>, r: Result<(),QueryError>) -> bool {
    let exact = match actor {
        Some(t) => 1 <= t.bytes <= 256 && t.trimmed && !t.control,
        None => false,
    };
    let good = match cursor { Some(s) => valid_cursor(s@,true), None => true };
    r == (if requests && !exact { Err(QueryError::Actor) }
        else if limit < 1 || limit > 200 { Err(QueryError::Limit) }
        else if !good { Err(QueryError::Cursor) }
        else { match times { Ok(()) => Ok(()), Err(e) => Err(QueryError::Time(e)) } })
}
}
