verus! {

pub open spec fn attachment_recording_rule<T>(
    observation: AttachmentObservation<T>, result: AttachmentRecording<T>,
) -> bool {
    match observation {
        AttachmentObservation::ContextReplay(replay) => match replay {
            Ok(settled) => result == AttachmentRecording::Continue(settled),
            Err(error) => if error.stale_authority || error.conflict {
                result is Conflict
            } else {
                result is OfferUnpublished
            },
        },
        AttachmentObservation::Published(operation) => {
            let pending = operation is Some && operation->Some_0.0 is UpdateSettings
                && (operation->Some_0.1 is DispatchFenced || operation->Some_0.1 is RecoveryRequired);
            if pending { result is SkipPending } else { result is OfferPublished }
        }
    }
}

}
