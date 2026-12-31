verus! {

pub open spec fn operation_caller_rule(expected: OperationCaller<'_>, current: OperationCaller<'_>, result: bool) -> bool {
    result <==> expected.subject@ == current.subject@ && expected.grants@.len() == current.grants@.len()
        && forall|i: int| 0 <= i < expected.grants@.len() ==> #[trigger] expected.grants@[i] == current.grants@[i]
}

pub open spec fn operation_authority_rule<S, C>(settings: Option<S>, command: Option<C>, result: OperationAuthority<S, C>) -> bool {
    match result {
        OperationAuthority::Settings(chosen) => settings == Some(chosen),
        OperationAuthority::Command(chosen) => settings is None && command == Some(chosen),
        OperationAuthority::Personal => settings is None && command is None,
    }
}

}
