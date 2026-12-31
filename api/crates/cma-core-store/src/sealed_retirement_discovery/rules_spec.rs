verus! {

pub open spec fn retirement_page_mode_rule(
    limit: u16, maximum: u16, cursor_current: bool, buckets_empty: bool, result: RetirementPageMode,
) -> bool {
    let request_valid = 1 <= limit <= maximum && cursor_current;
    &&& (result is Invalid <==> !request_valid)
    &&& (result is Empty <==> request_valid && buckets_empty)
    &&& (result is Scan <==> request_valid && !buckets_empty)
}

pub open spec fn retirement_page_key_rule(
    after: Option<&str>, result: RetirementPageKey<'_>,
) -> bool {
    &&& (result is StringId <==> after is None)
    &&& (result matches RetirementPageKey::After(id) ==>
        (after matches Some(last_scanned) && id@ == last_scanned@))
}

pub open spec fn retirement_page_checkpoint_rule(scanned: u16, limit: u16, result: bool) -> bool {
    result <==> (limit as int - scanned as int == 0)
}

/// `retirement_seal` as it is stored. The type name is the one that MongoDB reports.
pub enum StoredSeal {
    Missing,
    WithoutReceipt,
    WithReceipt,
}

/// The facts of one stored row that the query reads. An operator ID that is not text and an
/// operator fence that is not an integer are `None`.
pub ghost struct StoredRetirement {
    pub status: Seq<char>,
    pub lease_kind: Seq<char>,
    pub seal: StoredSeal,
    pub operator_id: Option<Seq<char>>,
    pub operator_fence: Option<int>,
    pub lease_id: Option<Seq<char>>,
    pub lease_fence: Option<int>,
}

pub open spec fn retirement_term_holds(term: RetirementTerm, row: StoredRetirement) -> bool {
    match term {
        RetirementTerm::Status(name) => row.status == name@,
        RetirementTerm::LeaseKind(name) => row.lease_kind == name@,
        RetirementTerm::SealHasReceipt => row.seal is WithReceipt,
        RetirementTerm::SealMissing => row.seal is Missing,
        RetirementTerm::OperatorIdIsText => row.operator_id is Some,
        RetirementTerm::OperatorFenceIsInteger => row.operator_fence is Some,
        RetirementTerm::OperatorIdIsLeaseId => row.operator_id == row.lease_id,
        RetirementTerm::OperatorFenceIsLeaseFence => row.operator_fence == row.lease_fence,
    }
}

pub open spec fn retirement_selected(query: RetirementQuery, row: StoredRetirement) -> bool {
    &&& retirement_term_holds(query.status, row)
    &&& retirement_term_holds(query.lease_kind, row)
    &&& retirement_term_holds(query.sealed, row)
        || forall |i: int| 0 <= i < 5 ==> retirement_term_holds(#[trigger] query.operator@[i], row)
}

/// A retiring Sandbox is due when its seal has a receipt, or when it has no seal and the operator
/// admitted exactly the retirement that now holds the lease.
pub open spec fn retirement_due(row: StoredRetirement) -> bool {
    &&& row.status == "retiring"@ && row.lease_kind == "retire_sandbox"@
    &&& match row.seal {
        StoredSeal::WithReceipt => true,
        StoredSeal::WithoutReceipt => false,
        StoredSeal::Missing => row.operator_id is Some && row.operator_fence is Some
            && (row.operator_id, row.operator_fence) == (row.lease_id, row.lease_fence),
    }
}

pub open spec fn retirement_query_rule(query: RetirementQuery) -> bool {
    &&& forall |row: StoredRetirement| #[trigger] retirement_selected(query, row) <==> retirement_due(row)
    &&& query.unsealed_type@ == "missing"@
}

/// The stored field that each term reads and what it asks of it.
pub open spec fn retirement_term_rule(term: RetirementTerm, test: RetirementTest) -> bool {
    match test {
        RetirementTest::Is(field, value) => {
            ||| term == RetirementTerm::Status(value) && field@ == "status"@
            ||| term == RetirementTerm::LeaseKind(value) && field@ == "op_lease.op_kind"@
        },
        RetirementTest::HasType(field, name) => {
            ||| term is SealHasReceipt && field@ == "retirement_seal.receipt"@ && name@ == "object"@
            ||| term is OperatorIdIsText && field@ == "operator_retirement_admission.op_id"@ && name@ == "string"@
        },
        RetirementTest::IsInteger(field) => term is OperatorFenceIsInteger && field@ == "operator_retirement_admission.op_fence"@,
        RetirementTest::Absent(field) => term is SealMissing && field@ == "retirement_seal"@,
        RetirementTest::SameInLease(field) => {
            ||| term is OperatorIdIsLeaseId && field@ == "op_id"@
            ||| term is OperatorFenceIsLeaseFence && field@ == "op_fence"@
        },
    }
}
}
