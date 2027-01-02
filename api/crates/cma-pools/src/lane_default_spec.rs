use cma_types::resource_access::has_non_whitespace;

verus! {

pub open spec fn first_image_rule(image: Option<&str>, first: Option<&str>) -> bool {
    first == if image matches Some(text) && has_non_whitespace(text@) {
        image
    } else {
        None
    }
}

pub open spec fn retarget_request_rule(pool: &str, replicas: u32, valid: bool) -> bool {
    valid <==> pool@.len() > 0 && replicas <= 1000
}

pub open spec fn retarget_keeps_operator_rule(operator: Option<u32>, replicas: u32, allowed: bool) -> bool {
    allowed <==> (operator matches Some(chosen) ==> chosen == replicas)
}

}
