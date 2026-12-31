verus! {
pub open spec fn managed_context_receipt_fields_rule(
    fields: ManagedContextReceiptFields<'_>, encoded: ReceiptTuple<'_>,
) -> bool {
    &&& encoded.0@ == "managed-context-v1"@
    &&& encoded.1@ == fields.handle@
    &&& encoded.2@ == fields.sandbox@
    &&& encoded.3 == fields.generation
    &&& encoded.4@ == fields.home@
    &&& encoded.5@ == fields.boot@
    &&& encoded.6@ == fields.path@
    &&& encoded.7@ == fields.session@
    &&& encoded.8 == fields.sequence
}
}
