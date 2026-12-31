use cma_conversation_service::body_intake::{body_reservation, retained_charge, reusable_charge};

verus! {

pub fn check_reusable_charge(held: usize, maximum: usize) {
    let actual = reusable_charge(held, maximum);
    let exact = reusable_charge(8, 8);
    let over = reusable_charge(9, 8);
    assert(exact && !over && (actual <==> held <= maximum)); // checks reusable_charge_rule with check_reusable_charge in body_intake_boundaries
}

pub fn check_body_reservation(hint: Option<u64>, maximum: usize) {
    let actual = body_reservation(hint, maximum);
    let small = body_reservation(Some(2), 8);
    let unknown = body_reservation(None, 8);
    let over = body_reservation(Some(9), 8);
    assert(small == 2 && unknown == 8 && over == 8 && (hint is None ==> actual == maximum as u32)); // checks body_reservation_rule with check_body_reservation in body_intake_boundaries
}

pub fn check_retained_charge(reserved: usize, observed: usize) {
    let actual = retained_charge(reserved, observed);
    let shorter = retained_charge(8, 2);
    let exact = retained_charge(8, 8);
    let excess = retained_charge(8, 9);
    assert(shorter == Some(2usize) && exact == Some(8usize) && excess is None
        && (actual is Some ==> actual->Some_0 == observed && observed <= reserved)); // checks retained_charge_rule with check_retained_charge in body_intake_boundaries
}
}
