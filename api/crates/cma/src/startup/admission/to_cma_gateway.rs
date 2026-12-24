//! Definitions that move to `cma-gateway`.

use super::*;

/// A disconnected caller cannot start a write after authentication. Once
/// admitted, the generation owns the write through completion.
#[derive(Clone)]
pub(crate) struct PostDispatch(pub(super) Weak<SubmissionDeadline>);

impl PostDispatch {
    pub(crate) fn track(
        request: &mut axum::extract::Request,
        until: tokio::time::Instant,
    ) -> Arc<SubmissionDeadline> {
        let waiting = Arc::new(SubmissionDeadline::new(until));
        request
            .extensions_mut()
            .insert(Self(Arc::downgrade(&waiting)));
        waiting
    }

    pub(crate) fn start_if_live(request: &axum::extract::Request) -> bool {
        let Some(dispatch) = request.extensions().get::<Self>() else {
            return true;
        };
        dispatch
            .0
            .upgrade()
            .is_some_and(|waiting| waiting.start_if_live())
    }
}
