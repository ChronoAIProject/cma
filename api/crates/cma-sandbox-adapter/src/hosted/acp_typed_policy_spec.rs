verus! {

pub open spec fn typed_shape_rule(nodes: usize, depth: usize, allowed: bool) -> bool {
    allowed <==> nodes <= 8192 && depth <= 64
}

pub open spec fn typed_string_rule(bytes: usize, maximum: usize, allowed: bool) -> bool {
    allowed <==> bytes <= maximum
}

pub open spec fn typed_layout_add_rule(a: usize, b: usize, result: Option<usize>) -> bool {
    match result {
        Some(total) => total as int == a as int + b as int,
        None => a as int + b as int > usize::MAX as int,
    }
}

pub open spec fn typed_layout_mul_rule(a: usize, b: usize, result: Option<usize>) -> bool {
    match result {
        Some(total) => total as int == a as int * b as int,
        None => a as int * b as int > usize::MAX as int,
    }
}

pub open spec fn typed_growth_slots_rule(length: usize, factor: usize, result: Option<usize>) -> bool {
    if length == 0 {
        result == Some(0usize)
    } else {
        match result {
            Some(slots) => slots as int == if (length as int * factor as int) < 4 { 4 } else { length as int * factor as int },
            None => length as int * factor as int > usize::MAX as int,
        }
    }
}

pub open spec fn typed_peak_rule(a: usize, b: usize, result: usize) -> bool {
    result == if a >= b { a } else { b }
}

}
