use cma_sandbox_adapter::{create_outcome::outcome, CreateDisposition, CreatePolicy};
use std::io;

#[test]
fn create_outcome_preserves_the_selected_transport_error_type() {
    let not_sent: kube::Result<()> = Err(kube::Error::Service(Box::new(io::Error::other(
        "fixture pre-dispatch failure",
    ))));
    let unanswered = Err(kube::Error::LinesCodecMaxLineLengthExceeded);
    for policy in [CreatePolicy::Pool, CreatePolicy::Allocation] {
        assert_eq!(
            outcome::<(), io::Error>(policy, &not_sent),
            CreateDisposition::NotSent,
        );
        assert_eq!(
            outcome::<(), std::fmt::Error>(policy, &not_sent),
            CreateDisposition::Unanswered,
        );
        assert_eq!(
            outcome::<(), io::Error>(policy, &unanswered),
            CreateDisposition::Unanswered,
        );
        assert_eq!(
            outcome::<(), io::Error>(policy, &Ok(())),
            CreateDisposition::Applied,
        );
    }
}
