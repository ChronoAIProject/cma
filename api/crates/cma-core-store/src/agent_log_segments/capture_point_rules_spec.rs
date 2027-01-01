verus! {

pub open spec fn admissible_point_sequence(sequences: Seq<u64>, through: u64, i: int) -> bool {
    &&& 1 <= sequences[i] <= through
    &&& i > 0 ==> sequences[i - 1] < sequences[i]
}

pub open spec fn captured_point_sequences(sequences: Seq<u64>, through: u64, valid: bool) -> bool {
    valid == (1 <= sequences.len() <= 32
        && (forall |i: int| 0 <= i < sequences.len()
            ==> #[trigger] admissible_point_sequence(sequences, through, i)))
}

}
