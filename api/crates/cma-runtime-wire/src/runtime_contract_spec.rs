verus! {

pub open spec fn runtime_contract_label_rule(found: Option<&str>, expected: &str, result: bool) -> bool {
    result <==> match found { None => false, Some(value) => value@ == expected@ }
}

}
