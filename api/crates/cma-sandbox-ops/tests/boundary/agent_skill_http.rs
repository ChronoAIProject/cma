use cma_sandbox_ops::agent_skills::{
    http::{bounded_body, classify_status},
    AgentSkillResolutionError,
};
use reqwest::StatusCode;

#[test]
fn ornn_status_preserves_success_and_refusal_classes() {
    use AgentSkillResolutionError::{Invalid, NotFound, Unavailable};

    let absent = NotFound("skill reference 7 is absent or inaccessible".into());
    let unavailable = Unavailable("skill reference 7: Ornn is temporarily unavailable".into());
    let invalid = Invalid("skill reference 7: Ornn refused the exact pinned reference".into());
    for (statuses, expected) in [
        (&[200, 204, 299][..], Ok(())),
        (&[403, 404], Err(absent)),
        (&[401, 408, 429, 500, 502, 503, 504, 599], Err(unavailable)),
        (
            &[199, 300, 400, 402, 405, 407, 409, 428, 430, 499, 600],
            Err(invalid),
        ),
    ] {
        for &code in statuses {
            assert_eq!(
                classify_status(7, StatusCode::from_u16(code).unwrap()),
                expected,
                "status {code}"
            );
        }
    }
}

#[tokio::test]
async fn ornn_response_keeps_the_exact_byte_limit() {
    let accepted = vec![b'x'; 1_048_576];
    let response = axum::http::Response::new(reqwest::Body::from(accepted.clone())).into();
    assert_eq!(bounded_body(response, 7).await.unwrap(), accepted);

    let response = axum::http::Response::new(reqwest::Body::from(vec![b'x'; 1_048_577])).into();
    assert_eq!(
        bounded_body(response, 7).await,
        Err(AgentSkillResolutionError::Invalid(
            "skill reference 7: Ornn response exceeds the byte limit".into()
        ))
    );
}
