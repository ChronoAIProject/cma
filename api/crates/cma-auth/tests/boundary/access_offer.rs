use cma_auth::access_offer::{refusal_answer, IssuanceFields};
use cma_auth::person_access::FetchAnswer;

#[test]
fn only_an_uncontradicted_application_refusal_disables_the_exchange() {
    for mask in 0u8..64 {
        let fields = IssuanceFields {
            binding_id: mask & 1 != 0,
            access_token: mask & 2 != 0,
            refresh_token: mask & 4 != 0,
            token_type: mask & 8 != 0,
            issued_token_type: mask & 16 != 0,
            expires_in: mask & 32 != 0,
        };
        for link in [false, true] {
            let answer = refusal_answer(403, "exchange_not_allowed", fields, link);
            let expected = if mask == 0 {
                FetchAnswer::NotOffered
            } else {
                FetchAnswer::Unclear
            };
            assert_eq!(answer, Some(expected), "mask {mask}");
            assert_eq!(
                refusal_answer(409, "consent_required", fields, link),
                if mask & 3 != 0 {
                    Some(FetchAnswer::Unclear)
                } else {
                    link.then_some(FetchAnswer::ConsentNeeded)
                }
            );
        }
    }
}
