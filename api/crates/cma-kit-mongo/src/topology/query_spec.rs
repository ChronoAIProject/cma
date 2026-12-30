verus! {
    pub open spec fn topology_hello_command_rule(command: (&str, i32)) -> bool {
        command.0@ == "hello"@ && command.1 == 1
    }

    #[verifier::prophetic]
    pub open spec fn hello_reply_checker_ready<D, E, V, C: FnOnce(D) -> Result<(), V>>(
        reply: Result<D, E>,
        check: C,
    ) -> bool {
        match reply {
            Ok(reply) => check.requires((reply,)),
            Err(_) => true,
        }
    }

    #[verifier::prophetic]
    pub open spec fn hello_reply_result<D, E, V, C: FnOnce(D) -> Result<(), V>>(
        reply: Result<D, E>,
        check: C,
        result: Result<Result<(), V>, E>,
    ) -> bool {
        match reply {
            Ok(reply) => match result {
                Ok(verdict) => check.ensures((reply,), verdict),
                Err(_) => false,
            },
            Err(error) => result == Err(error),
        }
    }
}
