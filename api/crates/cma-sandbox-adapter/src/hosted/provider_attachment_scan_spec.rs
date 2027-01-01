verus! {

pub open spec fn attachment_orders_rule(orders: Seq<Option<bool>>, allowed: bool) -> bool {
    !allowed <==> exists |i: int| 0 <= i < orders.len() && #[trigger] orders[i] == Some(false)
}

pub open spec fn attachment_receipt_matches(
    row: Option<(&str, &str)>, boot: &str, operation: &str,
) -> bool {
    match row {
        Some((row_boot, row_operation)) => row_boot@ == boot@ && row_operation@ == operation@,
        None => false,
    }
}

pub open spec fn first_attachment_receipt_rule(
    rows: Seq<Option<(&str, &str)>>, boot: &str, operation: &str, found: Option<usize>,
) -> bool {
    match found {
        Some(index) => index < rows.len() && attachment_receipt_matches(rows[index as int], boot, operation)
            && forall |i: int| 0 <= i < index ==> !attachment_receipt_matches(#[trigger] rows[i], boot, operation),
        None => forall |i: int| 0 <= i < rows.len() ==> !attachment_receipt_matches(#[trigger] rows[i], boot, operation),
    }
}

pub open spec fn attachment_boot_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn attachment_boot_id_rule(bytes: Seq<u8>, allowed: bool) -> bool {
    allowed <==> bytes.len() == 32
        && forall |i: int| 0 <= i < bytes.len() ==> attachment_boot_byte(#[trigger] bytes[i])
}

}
