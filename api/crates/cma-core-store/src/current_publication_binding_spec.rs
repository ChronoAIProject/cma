use crate::agent_log_reader_rules::publication_witness_owner;

verus! {

#[verifier::prophetic]
pub open spec fn current_publication_observations_ready<
    E, I: FnOnce() -> String, S: FnOnce() -> bool, D: FnOnce() -> Result<bool, E>,
>(
    format: i64, receipt: &PublicationPosition<'_>, agent: &str,
    incarnation: I, seal: S, digest: D,
) -> bool {
    publication_witness_owner(format, receipt.agent, agent, true) ==> {
        &&& incarnation.requires(()) && seal.requires(()) && digest.requires(())
        &&& forall |a: String, b: String|
            #[trigger] incarnation.ensures((), a) && #[trigger] incarnation.ensures((), b)
                ==> a@ == b@
        &&& !(seal.ensures((), true) && seal.ensures((), false))
        &&& forall |a: Result<bool, E>, b: Result<bool, E>|
            #[trigger] digest.ensures((), a) && #[trigger] digest.ensures((), b) ==> a == b
    }
}

#[verifier::prophetic]
pub open spec fn current_publication_binding_rule<
    E, I: FnOnce() -> String, S: FnOnce() -> bool, D: FnOnce() -> Result<bool, E>,
>(
    format: i64, receipt: &PublicationPosition<'_>, head: &PublicationPosition<'_>,
    position: PublicationResultPosition, agent: (&str, u64, u64),
    incarnation: I, seal: S, digest: D, result: Result<bool, E>,
) -> bool {
    if !publication_witness_owner(format, receipt.agent, agent.0, true) {
        result == Ok(false)
    } else {
        exists |live: String| #[trigger] incarnation.ensures((), live) && {
            let source = live@;
            let position_matches = receipt.incarnation@ == source
                && head.incarnation@ == source && receipt.agent@ == head.agent@
                && receipt.head_revision <= head.head_revision
                && (receipt.last_seq, receipt.active_ordinal) == (head.last_seq, head.active_ordinal)
                && (position.revision, position.last_seq) == (Some(agent.1), Some(agent.2));
            if !position_matches {
                result == Ok(false)
            } else {
                (seal.ensures((), false) && result == Ok(false))
                    || (seal.ensures((), true) && digest.ensures((), result))
            }
        }
    }
}

}
