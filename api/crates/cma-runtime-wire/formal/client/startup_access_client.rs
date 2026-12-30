mod startup_access_client {
    use cma_runtime_wire::wire::v4::{
        check_startup_access, ParsedStartupEndpoint, StartupAccessToolRefusal,
    };
    use vstd::prelude::*;

    verus! {

    pub fn check_startup_admission(
        width: usize, url: Option<ParsedStartupEndpoint<'_>>, token: &[u8],
    ) {
        let ghost missing_or_disallowed = match &url {
            None => true,
            Some(fields) => fields.username@.len() != 0
                || fields.password.is_some() || fields.query.is_some() || fields.fragment.is_some()
                || fields.host.is_none() || fields.path@ != "/api/v1/agent-tools"@
                || fields.scheme@ != "https"@,
        };
        let ghost bad_digit = exists|i: int| 7 <= i < token@.len() && {
            let byte = #[trigger] token@[i];
            !(48 <= byte <= 57 || 97 <= byte <= 102)
        };
        let result = check_startup_access(width, url, token);
        let ghost permitted = width < 2049 && !missing_or_disallowed && token@.len() == 71
            && token@.take(7) == seq![99u8, 109u8, 97u8, 95u8, 97u8, 116u8, 95u8] && !bad_digit;
        assert(result == if permitted { Ok(()) } else { Err(StartupAccessToolRefusal) }); // checks startup_access_admission with check_startup_admission in startup_access::startup_access_binds_parsed_endpoint_and_full_capability

        let mut sample = [b'a'; 71];
        sample[0] = b'c';
        sample[1] = b'm';
        sample[3] = b'_';
        sample[5] = b't';
        sample[6] = b'_';
        proof! {
            assert(sample@.take(7) =~= seq![99u8, 109u8, 97u8, 95u8, 97u8, 116u8, 95u8]);
            reveal_strlit("https");
            reveal_strlit("/api/v1/agent-tools");
            reveal_strlit("");
        }
        let accepted = check_startup_access(2048, Some(ParsedStartupEndpoint {
            scheme: "https", host: Some("example.test"), username: "", password: None,
            query: None, fragment: None, path: "/api/v1/agent-tools",
        }), &sample);
        let refused = check_startup_access(2049, Some(ParsedStartupEndpoint {
            scheme: "https", host: Some("example.test"), username: "", password: None,
            query: None, fragment: None, path: "/api/v1/agent-tools",
        }), &sample);
        assert(accepted == Ok(()) && refused == Err(StartupAccessToolRefusal));
    }

    }
}
