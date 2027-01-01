verus! {
    pub open spec fn same_given_text(left: Option<&str>, right: Option<&str>) -> bool {
        match (left, right) {
            (Some(left), Some(right)) => left@ == right@,
            (None, None) => true,
            _ => false,
        }
    }

    pub open spec fn same_actor_rule(left: Actor<'_>, right: Actor<'_>, same: bool) -> bool {
        same <==> match left {
            Actor::Human { subject } => right matches Actor::Human { subject: other } && subject@ == other@,
            Actor::Api { subject, delegation } => right matches Actor::Api { subject: other, delegation: given }
                && subject@ == other@ && same_given_text(delegation, given),
            Actor::Trigger { subject, launch } => right matches Actor::Trigger { subject: other, launch: given }
                && subject@ == other@ && launch@ == given@,
            Actor::Channel { bridge, grant, platform, chat, sender } => right matches Actor::Channel { bridge: b, grant: g, platform: p, chat: c, sender: s }
                && bridge@ == b@ && grant@ == g@ && platform@ == p@ && chat@ == c@ && sender@ == s@,
        }
    }

    pub open spec fn one_owner(left: Owner<'_>, right: Owner<'_>) -> bool {
        left.person == right.person && left.subject@ == right.subject@
    }

    pub open spec fn same_holder_rule(saved: Holder<'_>, asked: Holder<'_>, same: bool) -> bool {
        same <==> one_owner(saved.owner, asked.owner) && saved.agent@ == asked.agent@
    }

    pub open spec fn same_agent_creation_rule(current: Option<&str>, observed: &str, same: bool) -> bool {
        same <==> (current matches Some(current) && current@ == observed@)
    }

    pub open spec fn same_key_rule(saved: Key<'_>, asked: Key<'_>, same: bool) -> bool {
        same <==> saved.digest@ == asked.digest@ && saved.scope@ == asked.scope@
    }

    pub open spec fn same_receipt_holder_rule(saved: ReceiptHolder<'_>, asked: ReceiptHolder<'_>, same: bool) -> bool {
        same <==> {
            &&& saved.agent_created_at@ == asked.agent_created_at@
            &&& same_actor_rule(saved.actor, asked.actor, true)
            &&& same_holder_rule(saved.holder, asked.holder, true)
        }
    }

    pub open spec fn readable_receipt_rule(work: Work, readable: bool) -> bool {
        readable <==> work is Interrupt
    }

    pub open spec fn same_intent_rule(saved: &str, asked: &str, same: bool) -> bool {
        same <==> saved@ == asked@
    }

    pub open spec fn admitted_before_agent_rule(admitted: i128, created: i128, earlier: bool) -> bool {
        !earlier <==> created <= admitted
    }

    pub open spec fn named_response_rule(saved: Option<&str>, asked: &str, named: bool) -> bool {
        named <==> (saved matches Some(saved) && saved@ == asked@)
    }

    pub open spec fn read_answer_rule(saved: Response<'_>, asked: &str, agent: &str, owner: Option<Owner<'_>>, answer: ReadAnswer) -> bool {
        let named = named_response_rule(saved.id, asked, true);
        let same_agent = saved.holder.agent@ == agent@;
        let held = same_agent && (owner matches Some(owner) && one_owner(saved.holder.owner, owner));
        match answer {
            ReadAnswer::Damaged => !named || (held && !(saved.work is Message)),
            ReadAnswer::Concealed => named && (!same_agent || (owner is Some && !held)),
            ReadAnswer::Unscoped => named && same_agent && owner is None,
            ReadAnswer::Readable => named && held && saved.work is Message,
        }
    }

    pub open spec fn controlled_response_rule(saved: Response<'_>, asked: &str, holder: Holder<'_>, controlled: bool) -> bool {
        controlled <==> {
            &&& saved.work is Message
            &&& named_response_rule(saved.id, asked, true)
            &&& same_holder_rule(saved.holder, holder, true)
        }
    }

    pub open spec fn shows_metadata_rule(personal: bool, binding: Option<u64>, shown: bool) -> bool {
        !shown <==> !personal && binding is None
    }

    pub open spec fn personal_owner_rule(owner: Owner<'_>, caller: &str, personal: bool) -> bool {
        personal <==> owner.subject@ == caller@ && owner.person
    }

    pub open spec fn shows_review_rule(required: bool, owner: Owner<'_>, caller: &str, shown: bool) -> bool {
        shown <==> personal_owner_rule(owner, caller, true) && required
    }

    pub open spec fn review_page_rule(after: u64, limit: usize, most: usize, valid: bool) -> bool {
        valid <==> 0 < limit <= most && after <= i64::MAX
    }

    pub open spec fn review_item_rule(saved: Holder<'_>, asked: Holder<'_>, state: WorkState, dispatched: bool, valid: bool) -> bool {
        valid <==> same_holder_rule(saved, asked, true) && !(state is Ended) && dispatched
    }

    pub open spec fn same_read_rule(first: ReadKey<'_>, second: ReadKey<'_>, same: bool) -> bool {
        same <==> first.target_turn == second.target_turn && first.digest@ == second.digest@
    }

    pub open spec fn asks_source_rule(required: bool, before_replay: bool, asks: bool) -> bool {
        asks <==> !required && before_replay
    }

    pub open spec fn response_review_rule(required: bool, same_source: Option<bool>, review: bool) -> bool {
        review <==> required || same_source == Some(false)
    }

    pub open spec fn reads_snapshot_rule(personal: bool, shared_stream: bool, before_replay: bool, snapshot: bool) -> bool {
        !snapshot <==> !personal || shared_stream || before_replay
    }
}
