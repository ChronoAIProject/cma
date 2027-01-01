verus! {

pub open spec fn effect_field_rule<T>(value: Option<&T>, selected: EffectField<'_, T>) -> bool {
    match selected {
        EffectField::Missing => value is None,
        EffectField::Literal(observed) => value == Some(observed),
    }
}

}
