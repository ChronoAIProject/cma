use cma_sandbox_ops::outbox_channel::deliver_channel;
use std::future::ready;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Error {
    VersionConflict,
    Unavailable,
}

#[tokio::test]
async fn requalifies_only_after_version_conflict() {
    for (responses, expected, calls) in [
        (vec![Ok("evidence")], Ok("evidence"), vec![false]),
        (
            vec![Err(Error::VersionConflict), Ok("replacement")],
            Ok("replacement"),
            vec![false, true],
        ),
        (
            vec![Err(Error::VersionConflict), Err(Error::VersionConflict)],
            Err(Error::VersionConflict),
            vec![false, true],
        ),
        (
            vec![Err(Error::Unavailable)],
            Err(Error::Unavailable),
            vec![false],
        ),
    ] {
        let mut observed = Vec::new();
        let mut responses = responses.into_iter();
        let result = deliver_channel(
            |after| {
                observed.push(after);
                ready(responses.next().unwrap())
            },
            |error| *error == Error::VersionConflict,
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(observed, calls);
    }
}
