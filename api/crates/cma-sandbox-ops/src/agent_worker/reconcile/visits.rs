// A requested prefix already follows store order, so each completed visit
// can advance the cursor. Only requests moved ahead of a gap must wait.
pub(super) fn ordered<'a, T: 'a>(
    mut page: Vec<(bool, T)>,
    resume_in_order: &'a mut bool,
) -> impl ExactSizeIterator<Item = (bool, T)> + 'a {
    let prefix = if *resume_in_order {
        page.len()
    } else {
        page.iter().take_while(|(requested, _)| *requested).count()
    };
    page[prefix..].sort_by_key(|(requested, _)| !*requested);
    page.into_iter()
        .enumerate()
        .map(move |(index, (requested, agent))| {
            // If a promoted request consumes the slice, resume at the gap before
            // allowing it to jump the queue again.
            *resume_in_order = requested && index >= prefix;
            (*resume_in_order, agent)
        })
}

#[cfg(test)]
mod tests {
    use super::ordered;

    #[test]
    fn requested_prefix_advances_even_when_each_visit_exhausts_the_slice() {
        let mut resume = false;
        for first in 0..100 {
            let page = (first..(first + 32).min(100))
                .map(|id| (true, id))
                .collect();
            assert_eq!(ordered(page, &mut resume).next(), Some((false, first)));
        }
    }

    #[test]
    fn sustained_demand_still_reaches_all_hundred_agents_without_skipping_a_gap() {
        let mut resume = false;
        let mut first = 0;
        for slice in 0..200 {
            let page = (first..(first + 32).min(100))
                .map(|id| ((slice + id) % 3 == 0, id))
                .collect();
            let (promoted, id) = ordered(page, &mut resume).next().unwrap();
            if !promoted {
                assert_eq!(id, first);
                first += 1;
                if first == 100 {
                    return;
                }
            }
        }
        panic!("sweep stalled at Agent {first}");
    }

    #[test]
    fn slow_requested_agent_cannot_keep_reclaiming_the_same_slice() {
        let mut resume = false;
        let page = || vec![(false, 1), (true, 2), (true, 3)];
        assert_eq!(ordered(page(), &mut resume).next(), Some((true, 2)));
        assert_eq!(
            ordered(page(), &mut resume).collect::<Vec<_>>(),
            [(false, 1), (false, 2), (false, 3)]
        );
        assert_eq!(
            ordered(page(), &mut resume).collect::<Vec<_>>(),
            [(true, 2), (true, 3), (false, 1)]
        );
    }
}
