verus! {
    pub open spec fn admission_read_rule<S, P>(
        standing: Option<S>, preflight: Option<P>, read: AdmissionRead<S, P>,
    ) -> bool {
        match read {
            AdmissionRead::Allowed => standing is None,
            AdmissionRead::Unavailable => standing is Some && preflight is None,
            AdmissionRead::Check(service, check) => standing == Some(service) && preflight == Some(check),
        }
    }
}
