use super::*;

impl RecordingRetirementProvider {
    pub(crate) async fn settle_original_home(
        &self,
        store: &crate::store::MongoSandboxStore,
        home: &DebtCandidate,
        member: &str,
        now: i64,
    ) {
        let trace = self.trace_position();
        let release = self.home_release(home);
        let writer = store.outbox_debts();
        let ClaimOutcome::Claimed(claim) = writer
            .claim_in(home, member, now, now + 60_000)
            .await
            .unwrap()
        else {
            panic!("the original Home debt must be claimable");
        };
        let result = settle_claimed_home(&release, home, &claim, &|| true)
            .await
            .unwrap();
        self.assert_original_deleted(trace);
        assert_eq!(
            writer.finish_claim(&claim, result, now).await.unwrap(),
            WriteDisposition::Applied(OutboxStatus::Settled)
        );
    }

    pub(crate) fn trace_position(&self) -> (usize, usize) {
        let state = self.native.api.state.lock().unwrap();
        (state.calls.len(), state.assignments.len())
    }

    pub(crate) fn assert_original_deleted(&self, (from, assignments): (usize, usize)) {
        let after_delete = {
            let state = self.native.api.state.lock().unwrap();
            let mutations: Vec<_> = state.calls[from..]
                .iter()
                .enumerate()
                .filter(|(_, (method, _))| method != "GET")
                .collect();
            let [(claim_index, claim), (member_index, member)] = mutations.as_slice() else {
                panic!("expected only the original Claim and Sandbox deletes: {mutations:?}");
            };
            assert_eq!(claim.0, "DELETE");
            assert_eq!(claim.1, self.native.claim_path);
            assert_eq!(member.0, "DELETE");
            assert_eq!(member.1, api::MEMBER);
            assert!(claim_index < member_index);
            assert_eq!(state.assignments.len(), assignments);

            // The fixture owns one pool and one allocation. Check the whole
            // inventory so a replacement with a new name cannot pass.
            let allocation_prefixes = [
                self.native.claim_path.as_str(),
                api::MEMBER,
                api::POD,
                api::VOLUME,
            ]
            .map(|path| path.rsplit_once('/').unwrap().0);
            assert!(state.rows.keys().all(|path| {
                path.rsplit_once('/')
                    .is_none_or(|(prefix, _)| !allocation_prefixes.contains(&prefix))
            }));
            from + member_index + 1
        };
        assert_final_provider_reads(self, after_delete);
    }
}
