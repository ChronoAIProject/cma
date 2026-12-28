verus! {

pub open spec fn image_bytes_agree(
    image: Seq<u8>,
    offset: int,
    expected: Seq<u8>,
    count: int,
) -> bool {
    forall |index: int| 0 <= index < count ==> image[offset + index] == #[trigger] expected[index]
}

pub open spec fn image_bytes_match_at_rule(image: Seq<u8>, offset: int, expected: Seq<u8>) -> bool {
    &&& 0 <= offset <= image.len()
    &&& expected.len() <= image.len() - offset
    &&& image_bytes_agree(image, offset, expected, expected.len() as int)
}

}
