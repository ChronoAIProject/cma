verus! {
// The specification counts from January 1, using mathematical floor even
// for year zero. Each 400-year period has 146097 days.
pub open spec fn before_year(y: int) -> int {
    365 * (y - 1) + (y - 1) / 4 - (y - 1) / 100 + (y - 1) / 400
}

pub open spec fn leap(y: int) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

pub open spec fn month_length(y: int, m: int) -> int {
    if m == 2 { if leap(y) { 29 } else { 28 } }
    else if m == 4 || m == 6 || m == 9 || m == 11 { 30 }
    else { 31 }
}

pub open spec fn preceding(y: int, m: int) -> int {
    let prior: int = if m == 1 { 0 } else if m == 2 { 31 } else if m == 3 { 59 }
        else if m == 4 { 90 } else if m == 5 { 120 } else if m == 6 { 151 }
        else if m == 7 { 181 } else if m == 8 { 212 } else if m == 9 { 243 }
        else if m == 10 { 273 } else if m == 11 { 304 } else if m == 12 { 334 } else { 365 };
    prior + (if m > 2 && leap(y) { 1int } else { 0 })
}

pub open spec fn day_index(y: int, m: int, d: int) -> int {
    before_year(y) - before_year(1970) + preceding(y, m) + d - 1
}

pub open spec fn year_start(y: i64, r: i64) -> bool {
    &&& r == before_year(y as int)
    &&& -800 <= 400 * r - 146097 * (y - 1) <= 400
    &&& before_year(y + 1) == r + preceding(y as int, 13)
}

pub open spec fn month_start(y: i64, m: u32, r: i64) -> bool {
    &&& r == preceding(y as int, m as int)
    &&& m > 1 ==> r == preceding(y as int, m - 1) + month_length(y as int, m - 1)
}

pub open spec fn in_year(z: i64, y: i64, ord: i64, m: u32) -> bool {
    &&& 1970 <= y <= 600000000000
    &&& ord == z - day_index(y as int, 1, 1)
    &&& 1 <= m <= 12
    &&& preceding(y as int, m as int) <= ord < preceding(y as int, 13)

}

pub open spec fn day_number(y: i64, m: u32, d: u32, z: i64) -> bool {
    z == day_index(y as int, m as int, d as int)
}

pub open spec fn civil_date(z: int, r: (i64, u32, u32)) -> bool {
    let (y, m, d) = r;
    &&& 1970 <= y
    &&& 1 <= m <= 12
    &&& 1 <= d <= month_length(y as int, m as int)
    &&& day_index(y as int, m as int, d as int) == z
}

pub open spec fn utc_fields(input: Option<u64>, r: (i64,u32,u32,u32,u32,u32)) -> bool {
    let n = match input { Some(s) => s as int, None => 0 };
    let (y, m, d, hh, mm, ss) = r;
    &&& civil_date(n / 86400, (y, m, d))
    &&& hh <= 23 && mm <= 59 && ss <= 59
    &&& 3600 * hh + 60 * mm + ss == n % 86400
}
}

verus! {
pub open spec fn ascii_digits(s: Seq<u8>) -> bool {
    &&& s.len() >= 1 ==> 48 <= s[0] <= 57
    &&& s.len() >= 2 ==> 48 <= s[1] <= 57
    &&& s.len() >= 3 ==> 48 <= s[2] <= 57
    &&& s.len() >= 4 ==> 48 <= s[3] <= 57
}

pub open spec fn positional(s: Seq<u8>) -> int {
    if s.len() == 0 { 0 }
    else if s.len() == 1 { s[0] - 48 }
    else if s.len() == 2 { 10 * (s[0] - 48) + s[1] - 48 }
    else if s.len() == 3 { 100 * (s[0] - 48) + 10 * (s[1] - 48) + s[2] - 48 }
    else { 1000 * (s[0] - 48) + 100 * (s[1] - 48) + 10 * (s[2] - 48) + s[3] - 48 }
}

pub open spec fn decimal(s: Seq<u8>, r: Option<u32>) -> bool {
    match r {
        None => !ascii_digits(s),
        Some(v) => ascii_digits(s) && v == positional(s) && v <= 9999 && (s.len() <= 2 ==> v <= 99),
    }
}

pub open spec fn timestamp(s: Seq<u8>, r: Option<u64>) -> bool {
    let y = s.subrange(0,4);
    let m = s.subrange(5,7);
    let d = s.subrange(8,10);
    let h = s.subrange(11,13);
    let min = s.subrange(14,16);
    let sec = s.subrange(17,19);
    let valid = {
        &&& s.len() == 20
        &&& s[4] == 45 && s[7] == 45 && s[10] == 84 && s[13] == 58 && s[16] == 58 && s[19] == 90
        &&& ascii_digits(y) && ascii_digits(m) && ascii_digits(d)
        &&& ascii_digits(h) && ascii_digits(min) && ascii_digits(sec)
        &&& 1970 <= positional(y) <= 9999 && 1 <= positional(m) <= 12
        &&& 1 <= positional(d) <= month_length(positional(y), positional(m))
        &&& positional(h) <= 23 && positional(min) <= 59 && positional(sec) <= 59
    };
    match r {
        None => !valid,
        Some(n) => {
            &&& valid && n <= 253402300799
            &&& n == day_index(positional(y), positional(m), positional(d)) * 86400
                + positional(h) * 3600 + positional(min) * 60 + positional(sec)
        },
    }
}
}
