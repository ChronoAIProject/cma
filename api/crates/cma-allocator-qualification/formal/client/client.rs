use cma_allocator_qualification::qualification_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_status_prefix() {
    let prefix: &[u8] = &[b'V', b'm', b'R', b'S', b'S', b':'];
    let tail_line: &[u8] = &[b'V', b'm', b'R', b'S', b'S', b':', b' ', b'1', b' ', b'k', b'B'];
    let short_line: &[u8] = &[b'V', b'm', b'R', b'S', b'S'];
    let case_line: &[u8] = &[b'V', b'm', b'R', b's', b's', b':'];
    let padded_line: &[u8] = &[b' ', b'V', b'm', b'R', b'S', b'S', b':'];
    let exact = status_has_prefix(prefix, prefix);
    let tail = status_has_prefix(tail_line, prefix);
    let short = status_has_prefix(short_line, prefix);
    let case = status_has_prefix(case_line, prefix);
    let padding = status_has_prefix(padded_line, prefix);
    proof {
        assert(prefix@.len() == 6 && tail_line@.len() == 11 && short_line@.len() == 5);
        assert(case_line@.len() == 6 && padded_line@.len() == 7);
        assert(prefix@[0] == tail_line@[0] && prefix@[1] == tail_line@[1]
            && prefix@[2] == tail_line@[2] && prefix@[3] == tail_line@[3]
            && prefix@[4] == tail_line@[4] && prefix@[5] == tail_line@[5]);
        assert forall |i: int| 0 <= i < prefix@.len() implies
            #[trigger] prefix@[i] == tail_line@[i] by {
            assert(i == 0 || i == 1 || i == 2 || i == 3 || i == 4 || i == 5);
        }
        assert(prefix@[3] == b'S' && case_line@[3] == b's');
        assert(prefix@[0] == b'V' && padded_line@[0] == b' ');
    }
    assert(exact && tail && !short && !case && !padding); // checks status_prefix_rule as status-prefix with check_status_prefix in public_run_checks_foreign_frees_and_propagates_failures
}

proof fn pin_status_prefix() {
    assert(status_prefix_rule(seq![86u8, 109, 82, 83, 83, 58], seq![86u8, 109, 82, 83, 83, 58], true));
    assert(status_prefix_rule(seq![86u8, 109, 82, 83, 83], seq![86u8, 109, 82, 83, 83, 58], false));
}

pub fn check_first_status_field() {
    let status: &[u8] = &[b'x', b'P', b'\n', b'P', b':', b'1', b'\n', b'P', b':', b'2'];
    let prefix: &[u8] = &[b'P', b':'];
    let missing: &[u8] = &[b'Q', b':'];
    let first = first_status_field(status, prefix);
    let absent = first_status_field(status, missing);
    proof {
        assert(status@ =~= seq![120u8, 80, 10, 80, 58, 49, 10, 80, 58, 50]);
        assert(prefix@ =~= seq![80u8, 58]);
        assert(missing@ =~= seq![81u8, 58]);
        assert(status_field_at(status@, prefix@, 3));
        assert forall |offset: int| 0 <= offset < 3 implies
            !status_field_at(status@, prefix@, offset) by {
            assert(offset == 0 || offset == 1 || offset == 2);
        }
        assert forall |offset: int| 0 <= offset < status@.len() implies
            !status_field_at(status@, missing@, offset) by {
            assert(offset == 0 || offset == 3 || offset == 7 || status@[offset - 1] != b'\n');
        }
    }
    assert(first == Some(3) && absent is None); // checks first_status_field_rule as first-status-field with check_first_status_field in public_run_checks_foreign_frees_and_propagates_failures
}

pub fn check_status_line_end() {
    let bytes: &[u8] = &[b'1', b'\n', b'2', b'\n'];
    let end = status_line_end(bytes);
    let complete = status_line_end(&[b'3']);
    proof { assert(bytes@ =~= seq![49u8, 10, 50, 10]); }
    assert(end == 1 && complete == 1); // checks status_line_end_rule as status-line-end with check_status_line_end in public_run_checks_foreign_frees_and_propagates_failures
}

pub fn check_kib_suffix() {
    let unit: &[u8] = &[b'k', b'B'];
    let number_and_unit: &[u8] = &[b'1', b'2', b'3', b'k', b'B'];
    let upper_unit: &[u8] = &[b'1', b'2', b'3', b'K', b'B'];
    let partial_unit: &[u8] = &[b'B'];
    let exact = kib_value_end(unit);
    let after_number = kib_value_end(number_and_unit);
    let wrong_case = kib_value_end(upper_unit);
    let one_byte = kib_value_end(partial_unit);
    proof {
        assert(unit@.len() == 2 && unit@[0] == b'k' && unit@[1] == b'B');
        assert(number_and_unit@.len() == 5 && number_and_unit@[3] == b'k' && number_and_unit@[4] == b'B');
        assert(upper_unit@.len() == 5 && upper_unit@[3] == b'K');
        assert(partial_unit@.len() == 1);
    }
    assert(exact == Some(0) && after_number == Some(3) && wrong_case.is_none() && one_byte.is_none()); // checks kib_suffix_rule as kib-suffix with check_kib_suffix in public_run_checks_foreign_frees_and_propagates_failures
}

proof fn pin_kib_suffix() {
    assert(kib_suffix_rule(seq![107u8, 66], Some(0)));
    assert(kib_suffix_rule(seq![107u8], None));
    assert(!kib_suffix_rule(seq![75u8, 66], Some(0)));
}

pub fn check_decimal() {
    let signed_bytes: &[u8] = &[b'+', b'1'];
    let padded_bytes: &[u8] = &[b'0', b'9'];
    let plus_bytes: &[u8] = &[b'+'];
    let negative_bytes: &[u8] = &[b'-', b'0'];
    let signed = parse_decimal(signed_bytes);
    let padded = parse_decimal(padded_bytes);
    let bare_plus = parse_decimal(plus_bytes);
    let negative = parse_decimal(negative_bytes);
    proof {
        assert(signed_bytes@ =~= seq![43u8, 49]);
        assert(padded_bytes@ =~= seq![48u8, 57]);
        assert(plus_bytes@ =~= seq![43u8]);
        assert(negative_bytes@ =~= seq![45u8, 48]);
        // Pin accepted numeric values independently of the machine arithmetic.
        assert(decimal_rule(seq![43u8, 49], Some(1))) by (compute);
        assert(decimal_rule(seq![48u8, 57], Some(9))) by (compute);
        assert(decimal_rule(seq![43u8], None)) by (compute);
        assert(decimal_rule(seq![45u8, 48], None)) by (compute);
    }
    assert(signed == Some(1) && padded == Some(9) && bare_plus.is_none() && negative.is_none()); // checks decimal_rule as decimal with check_decimal in public_run_checks_foreign_frees_and_propagates_failures
}

proof fn pin_decimal() {
    assert(decimal_rule(seq![48u8], Some(0))) by (compute);
    assert(!decimal_rule(seq![48u8], Some(1))) by (compute);
    assert(decimal_rule(seq![43u8], None));
    assert(!decimal_rule(seq![43u8], Some(0)));
}

pub fn check_live_blocks() {
    let none = no_live_blocks(0);
    let one = no_live_blocks(1);
    assert(none && !one); // checks live_blocks_rule as live-blocks with check_live_blocks in public_run_checks_foreign_frees_and_propagates_failures
}

proof fn pin_live_blocks() {
    assert(live_blocks_rule(0, true));
    assert(!live_blocks_rule(1, true));
}

pub fn check_deadline() {
    let last = before_deadline(119);
    let first_refusal = before_deadline(120);
    assert(last && !first_refusal); // checks deadline_rule as deadline with check_deadline in public_run_checks_foreign_frees_and_propagates_failures
}

proof fn pin_deadline() {
    assert(deadline_rule(119, true));
    assert(!deadline_rule(120, true));
}

pub fn check_retained_growth() {
    let below = retained_growth(111, 110);
    let equal = retained_growth(111, 111);
    let above = retained_growth(111, 112);
    assert(below == 0 && equal == 0 && above == 1); // checks retained_growth_rule as retained-growth with check_retained_growth in public_run_checks_foreign_frees_and_propagates_failures
}

proof fn pin_retained_growth() {
    assert(retained_growth_rule(111, 110, 0));
    assert(retained_growth_rule(111, 112, 1));
    assert(!retained_growth_rule(111, 112, 0));
}

pub fn check_retention_limit() {
    let last = within_retention_limit(24576);
    let first_refusal = within_retention_limit(24577);
    assert(last && !first_refusal); // checks retention_limit_rule as retention-limit with check_retention_limit in public_run_checks_foreign_frees_and_propagates_failures
}

proof fn pin_retention_limit() {
    assert(retention_limit_rule(24576, true));
    assert(!retention_limit_rule(24577, true));
}

pub fn check_retention_refusal() {
    let baseline = 4096;
    let falling = retention_refusal(baseline, 0);
    let allowed = retention_refusal(baseline, 28672);
    let refused = retention_refusal(baseline, 28673);
    assert(falling is None && allowed is None && refused == Some(24577)); // checks retention_refusal_rule as retention-refusal with check_retention_refusal in public_run_checks_foreign_frees_and_propagates_failures
}

pub fn check_block_dimensions() {
    let first = block_dimensions(0, 0, 0);
    let first_worker_offset = block_dimensions(0, 1, 0);
    let first_round_offset = block_dimensions(1, 0, 0);
    let last_in_cycle = block_dimensions(0, 0, 10);
    let repeated = block_dimensions(0, 0, 11);
    let aligned_without_growth = block_dimensions(0, 0, 7);
    let growth_without_alignment = block_dimensions(0, 0, 3);
    let ghost exact = first == (31, 64, true)
        && first_worker_offset == (63, 64, true)
        && first_round_offset == (63, 64, true)
        && last_in_cycle == (32735, 8, false)
        && repeated == (31, 8, false)
        && aligned_without_growth == (4095, 64, false)
        && growth_without_alignment == (255, 8, true);
    assert(exact); // checks block_dimensions_rule as block-dimensions with check_block_dimensions in public_run_checks_foreign_frees_and_propagates_failures
}

proof fn pin_block_dimensions() {
    assert(block_dimensions_rule(0, 0, 0, (31, 64, true)));
    assert(!block_dimensions_rule(0, 0, 0, (31, 8, true)));
    assert(block_dimensions_rule(0, 0, 10, (32735, 8, false)));
    assert(block_dimensions_rule(0, 0, 11, (31, 8, false)));
}

pub fn check_grown_size() {
    let empty = grown_size(0);
    let smallest = grown_size(1);
    let last = grown_size(usize::MAX - 7);
    let first_overflow = grown_size(usize::MAX - 6);
    assert(empty == Some(7) && smallest == Some(8) && last == Some(usize::MAX) && first_overflow.is_none()); // checks grown_size_rule as grown-size with check_grown_size in public_run_checks_foreign_frees_and_propagates_failures
}

proof fn pin_grown_size() {
    assert(grown_size_rule(0, Some(7)));
    assert(!grown_size_rule(0, None));
    assert(grown_size_rule(1, Some(8)));
    assert(grown_size_rule((usize::MAX - 7) as usize, Some(usize::MAX)));
    assert(!grown_size_rule((usize::MAX - 6) as usize, Some(usize::MAX)));
}

pub fn check_allocation_step() {
    let refused = allocation_step(None::<usize>, true);
    let ungrown = allocation_step(Some(71usize), false);
    let grown = allocation_step(Some(73usize), true);
    let ghost exact = refused == AllocationStep::Refuse && ungrown == AllocationStep::Keep(71)
        && grown == AllocationStep::Resize(73);
    assert(exact); // checks allocation_step_rule as allocation-step with check_allocation_step in public_run_checks_foreign_frees_and_propagates_failures
}

proof fn pin_allocation_step() {
    assert(allocation_step_rule(None::<usize>, true, AllocationStep::Refuse));
    assert(!allocation_step_rule(None::<usize>, true, AllocationStep::Keep(0)));
    assert(!allocation_step_rule(None::<usize>, true, AllocationStep::Resize(0)));
    assert(allocation_step_rule(Some(71usize), false, AllocationStep::Keep(71)));
    assert(allocation_step_rule(Some(73usize), true, AllocationStep::Resize(73)));
    assert(!allocation_step_rule(Some(73usize), true, AllocationStep::Resize(71)));
}

pub fn check_checkpoint() {
    let before_warmup = checkpoint(255);
    let warmup = checkpoint(256);
    let after_warmup = checkpoint(257);
    let before_period = checkpoint(511);
    let first_period = checkpoint(512);
    let final_round = checkpoint(4096);
    let ghost exact = before_warmup is None && warmup is Baseline && after_warmup is None
        && before_period is None && first_period is Retention && final_round is Retention;
    assert(exact); // checks checkpoint_rule as checkpoint with check_checkpoint in public_run_checks_foreign_frees_and_propagates_failures
}

proof fn pin_checkpoint() {
    assert(checkpoint_rule(255, Checkpoint::None));
    assert(checkpoint_rule(256, Checkpoint::Baseline));
    assert(!checkpoint_rule(256, Checkpoint::Retention));
    assert(checkpoint_rule(511, Checkpoint::None));
    assert(checkpoint_rule(512, Checkpoint::Retention));
}

pub fn check_peak_retention() {
    let increasing = peak_retention(36, 103);
    let decreasing = peak_retention(103, 36);
    assert(increasing == 103 && decreasing == 103); // checks peak_retention_rule as peak-retention with check_peak_retention in public_run_checks_foreign_frees_and_propagates_failures
}

proof fn pin_peak_retention() {
    assert(peak_retention_rule(103, 36, 103));
    assert(!peak_retention_rule(103, 36, 36));
}

pub fn check_completion() {
    let exercise = complete_workers(Err(71u32), true, Err(83u32));
    let panic = complete_workers(Ok(37), true, Err(83u32));
    let sample = complete_workers(Ok(37), false, Err(83u32));
    let success = complete_workers(Ok(37), false, Ok::<usize, u32>(43));
    let ghost exact = exercise == Err(CompletionError::Reported(71))
        && panic == Err(CompletionError::WorkerPanicked)
        && sample == Err(CompletionError::Reported(83))
        && success == Ok((37, 43));
    assert(exact); // checks completion_rule as completion with check_completion in public_run_checks_foreign_frees_and_propagates_failures
}

proof fn pin_completion() {
    assert(completion_rule(Err(71u32), true, Err(83u32), Err(CompletionError::Reported(71))));
    assert(!completion_rule(Err(71u32), true, Err(83u32), Err(CompletionError::WorkerPanicked)));
    assert(completion_rule(Ok(37), false, Ok::<usize, u32>(43), Ok((37, 43))));
}

}

verus! {

pub fn check_leading_space_width() {
    let bytes: &[u8] = &[32u8, 48];
    let width = leading_space_width(bytes);
    proof {
        assert(bytes@ =~= seq![32u8, 48]);
        assert(bytes@.take(1) =~= seq![32u8]);
        assert(unicode_space(bytes@.take(1)));
    }
    assert(width == 1); // checks leading_space as leading-space with check_leading_space_width in public_run_checks_foreign_frees_and_propagates_failures
}

pub fn check_trailing_space_width() {
    let bytes: &[u8] = &[65u8, 13];
    let width = trailing_space_width(bytes);
    proof {
        assert(bytes@ =~= seq![65u8, 13]);
        assert(bytes@.skip(1) =~= seq![13u8]);
        assert(bytes@.skip(0) =~= bytes@);
        assert(unicode_space(bytes@.skip(1)));
        assert(!unicode_space(bytes@.skip(0)));
    }
    assert(width == 1); // checks trailing_space as trailing-space with check_trailing_space_width in public_run_checks_foreign_frees_and_propagates_failures
}

pub fn check_trim_range(bytes: &[u8]) {
    let bounds = trim_range(bytes);
    assert(bounds.0 <= bounds.1 && bounds.1 <= bytes@.len()); // checks trimmed_range as trimmed-range with check_trim_range in public_run_checks_foreign_frees_and_propagates_failures
}

pub fn check_value_range(status: &[u8], prefix: &[u8]) {
    let result = value_range(status, prefix);
    assert(result is None ==> first_status_field_rule(status@, prefix@, None)); // checks status_value_range as status-value-range with check_value_range in public_run_checks_foreign_frees_and_propagates_failures
}

pub fn check_rss_range(status: &str) {
    let result = rss_range(status);
    assert(status_value_range(status.spec_bytes(), b"VmRSS:"@, result)); // checks rss_range_rule as rss-range with check_rss_range in public_run_checks_foreign_frees_and_propagates_failures
}

pub fn check_rss_value(status: &str) {
    let value = rss_value(status);
    assert(value is None ==> first_status_field_rule(status.spec_bytes(), b"VmRSS:"@, None)); // checks rss_value_rule as rss-value with check_rss_value in public_run_checks_foreign_frees_and_propagates_failures
}

}
