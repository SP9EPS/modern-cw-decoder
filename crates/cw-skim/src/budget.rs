/// Shares `budget` decoders between `free_to.len()` bands and gives the number of decoders of each.
///
/// `ranked` is the band of every track that wants a decoder, the strongest first ([`cw_iq::bandpool::rank_bands`]). Every band
/// is guaranteed `budget / (2 · bands)` decoders (rounded down) for its strongest tracks; the rest of the budget goes to the
/// strongest of the remaining tracks of all bands, so a guarantee that a band does not use goes to the common pool. Decoders
/// that no known track asks for are divided between the bands marked in `free_to` (the ones that look at new frames; all
/// bands when none is marked), so that a track that appears in this step can be opened at once. The sum of the result is never
/// above `budget`, and equals it unless there are no bands.
pub fn share_budget(ranked: &[usize], free_to: &[bool], budget: usize) -> Vec<usize> {
    share_capped(ranked, free_to, budget, budget)
}

pub(crate) fn share_capped(
    ranked: &[usize],
    free_to: &[bool],
    budget: usize,
    ceiling: usize,
) -> Vec<usize> {
    let n = free_to.len();
    let mut cap = vec![0usize; n];
    if n == 0 {
        return cap;
    }
    let minimum = (budget / (2 * n)).min(ceiling);
    let mut free = budget;
    let mut rest = Vec::new();
    for &band in ranked {
        match cap.get_mut(band) {
            Some(c) if *c < minimum => {
                *c += 1;
                free -= 1;
            }
            Some(_) => rest.push(band),
            None => {}
        }
    }
    for band in rest {
        if free == 0 {
            break;
        }
        if cap[band] < ceiling {
            cap[band] += 1;
            free -= 1;
        }
    }
    let all = !free_to.iter().any(|&f| f);
    let mut takers: Vec<_> = (0..n).filter(|&k| all || free_to[k]).collect();
    while free > 0 {
        takers.retain(|&k| cap[k] < ceiling);
        if takers.is_empty() {
            break;
        }
        let (each, extra) = (free / takers.len(), free % takers.len());
        for (i, &k) in takers.iter().enumerate() {
            let give = (each + usize::from(i < extra)).min(ceiling - cap[k]);
            cap[k] += give;
            free -= give;
        }
    }
    cap
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sum(v: &[usize]) -> usize {
        v.iter().sum()
    }

    #[test]
    fn a_weak_band_keeps_its_minimum() {
        // band 0 has 400 strong tracks, bands 1 and 2 five weak ones each: minimum 226 / 6 = 37, more than they have
        let mut ranked = vec![0; 400];
        ranked.extend([1, 2].repeat(5));
        let cap = share_budget(&ranked, &[true; 3], 226);
        assert_eq!(cap, [216, 5, 5]);
        // and when they have more than the minimum they get just that
        ranked.extend([1, 2].repeat(60));
        let cap = share_budget(&ranked, &[true; 3], 226);
        assert_eq!(cap, [152, 37, 37]);
    }

    #[test]
    fn a_band_that_is_the_strongest_gets_the_pool() {
        let ranked = [vec![1; 20], vec![0; 20]].concat();
        // minimum 10 / 4 = 2 each, the other six go to the strongest: band 1
        assert_eq!(share_budget(&ranked, &[true, true], 10), [2, 8]);
    }

    #[test]
    fn the_free_decoders_go_to_the_bands_with_frames() {
        assert_eq!(share_budget(&[], &[true; 2], 10), [5, 5]);
        assert_eq!(share_budget(&[], &[false, true, true], 7), [0, 4, 3]);
        assert_eq!(share_budget(&[0, 0], &[false, true], 8), [2, 6]);
        // nobody looks at new frames: everybody
        assert_eq!(share_budget(&[], &[false; 4], 6), [2, 2, 1, 1]);
        // one band: all the budget, whatever it has
        assert_eq!(share_budget(&[0, 0, 0], &[true], 226), [226]);
        assert_eq!(share_budget(&[0; 300], &[true], 226), [226]);
    }

    #[test]
    fn a_full_band_leaves_its_excess_for_other_bands() {
        let ranked = [vec![0; 600], vec![1; 400]].concat();
        assert_eq!(share_capped(&ranked, &[true; 2], 1024, 512), [512, 512]);
        assert_eq!(share_capped(&ranked, &[true; 2], 1024, 384), [384, 384]);
    }

    #[test]
    fn the_budget_is_never_exceeded() {
        for n in 1..10usize {
            for tracks in [0, 1, 3, 100, 500] {
                let ranked: Vec<usize> = (0..tracks).map(|i| (i * 7 + i / 3) % n).collect();
                for budget in [n, 32, 226] {
                    let cap = share_budget(&ranked, &vec![true; n], budget);
                    assert_eq!(sum(&cap), budget, "{n} {tracks} {budget}: {cap:?}");
                    let known = |k: usize| ranked.iter().filter(|&&b| b == k).count();
                    let min = budget / (2 * n);
                    for (k, &c) in cap.iter().enumerate() {
                        assert!(c >= min.min(known(k)), "{n} {tracks} {budget} {k}: {cap:?}");
                    }
                }
            }
        }
        assert!(share_budget(&[0], &[], 5).is_empty());
    }
}
