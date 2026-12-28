//! Elementary functions and the evidence of marks for whole batches: plain loops that the compiler turns into vector code
//! (SPEC §35, "Dowód kreski").

/// e^x (polynomial of the Cephes library).
#[inline(always)]
pub(super) fn exp(x: f32) -> f32 {
    /// 1.5 · 2²³: a small number added to it is rounded to a whole one, which stands in the low bits.
    const WHOLE: f32 = 12_582_912.0;
    let x = x.clamp(-87.0, 88.0);
    // n = the largest whole number up to v
    let v = x * std::f32::consts::LOG2_E + 0.5;
    let t = (v + WHOLE) - WHOLE;
    let n = if t > v { t - 1.0 } else { t };
    let r = x - n * 0.693_359_4 + n * 2.121_944_4e-4;
    let p = 1.987_569_2e-4_f32;
    let p = p * r + 1.398_2e-3;
    let p = p * r + 8.333_452e-3;
    let p = p * r + 4.166_58e-2;
    let p = p * r + 1.666_666_5e-1;
    let p = p * r + 5.0e-1;
    let y = p * r * r + r + 1.0;
    // times 2^n
    y * f32::from_bits(((n + WHOLE).to_bits() << 23).wrapping_add(0x3f80_0000))
}

/// ln x for a positive normal x, within 2e-5.
#[inline(always)]
pub(super) fn ln_near(x: f32) -> f32 {
    let b = x.to_bits() as i32;
    let e = (b - 0x3f35_04f3) >> 23;
    let f = f32::from_bits((b - (e << 23)) as u32) - 1.0;
    let p = ((0.179_686 * f - 0.272_26) * f + 0.335_873) * f - 0.499_332;
    f + f * f * p + std::f32::consts::LN_2 * e as f32
}

/// ln x for a positive normal x, within 0.03.
#[inline(always)]
fn ln_rough(x: f32) -> f32 {
    const UNIT: f32 = std::f32::consts::LN_2 / 8_388_608.0;
    (x.to_bits() as i32 - 0x3f7a_7efa) as f32 * UNIT
}

/// `(e^x / I0(x))^2`, x >= 0, with the modified Bessel function I0: `ln I0(x) = x - ln(bessel(x)) / 2` within 0.004.
#[inline(always)]
pub(super) fn bessel(x: f32) -> f32 {
    1.0 + 2.0 * x + x * x * (1.1171 + 2.0002 * x) / (1.0 + (0.4365 + 0.467 * x) * x)
}

/// ln I0(x) in double precision, for single values.
pub(super) fn ln_i0_f64(x: f64) -> f64 {
    if x < 3.75 {
        let t = (x / 3.75) * (x / 3.75);
        (1.0 + t
            * (3.515_622_9
                + t * (3.089_942_4
                    + t * (1.206_749_2 + t * (0.265_973_2 + t * (0.036_076_8 + t * 0.004_581_3))))))
            .ln()
    } else {
        let u = 3.75 / x;
        let p = 0.398_942_28
            + u * (0.013_285_92
                + u * (0.002_253_19
                    + u * (-0.001_575_65
                        + u * (0.009_162_81
                            + u * (-0.020_577_06
                                + u * (0.026_355_37 + u * (-0.016_476_33 + u * 0.003_923_77)))))));
        x + (p / x.sqrt()).ln()
    }
}

/// Marks per block.
pub(super) const LANES: usize = 32;

/// A value for every mark of a block.
type V = [f32; LANES];

/// A block of possible marks: what was measured, the state of the hypothesis before each, and the result.
#[derive(Clone)]
pub(super) struct Block {
    /// Correlation with the tone over the noise variance and its magnitude, sum of 1 / variance and its mean, measured level
    /// (dB), duration (s).
    pub r: V,
    pub i: V,
    pub ax: V,
    pub l: V,
    pub iv: V,
    pub meas: V,
    pub dur: V,
    /// Level before (dB) and its amplitude, phase reference and its length, gap before the mark (s).
    pub lev0: V,
    pub a0: V,
    pub kr0: V,
    pub ki0: V,
    pub k0: V,
    pub gap: V,
    /// Evidence, level and phase reference after the mark.
    pub ll: V,
    pub lev: V,
    pub kr: V,
    pub ki: V,
}

impl Default for Block {
    fn default() -> Block {
        let (z, o) = ([0f32; LANES], [1f32; LANES]);
        Block {
            r: z,
            i: z,
            ax: z,
            l: o,
            iv: o,
            meas: z,
            dur: z,
            lev0: z,
            a0: o,
            kr0: z,
            ki0: z,
            k0: z,
            gap: z,
            ll: z,
            lev: z,
            kr: z,
            ki: z,
        }
    }
}

/// The channel and the constants of the evidence.
#[derive(Clone, Copy)]
pub(super) struct Law {
    /// Random walk of the phase (rad²/s) and of the level (dB²/s).
    pub phase: f32,
    pub level: f32,
    /// Share of the carrier power that counts as noise.
    pub evm: f32,
    /// The least evidence that a mark can have: a fade may hide it.
    pub least: f32,
    /// Variance of the level of the first mark, and of a sudden change (dB²).
    pub level_var: f32,
    pub v_jump: f32,
    /// ln of the chance that the level stays / jumps, that the phase goes on / starts anew.
    pub ln_stay: f32,
    pub ln_jump: f32,
    pub ln_old: f32,
    pub ln_new: f32,
}

/// What a block of hypotheses expects: evidence of the old level, phase reference after the gap, its length, [`bessel`] of it.
struct Before {
    energy: V,
    kr: V,
    ki: V,
    k: V,
    reference: V,
}

/// Evidence, step of the level, gain and "the phase goes on" (1 or 0).
type Moved = [V; 4];

/// The evidence when the level changes with the variance `var` and the `ln` chance `chance`; differences beyond `limit` (dB)
/// count as that.
#[inline(always)]
fn moved(b: &Block, c: &Law, x: &Before, var: &V, chance: f32, limit: f32) -> Moved {
    const DB: f32 = std::f32::consts::LN_10 / 20.0;
    /// 1 / (2 DB²): the curvature of the evidence over the level.
    const CURVE: f32 = 37.7;
    // in short steps for the whole block: the processor works on several marks at once only while what it waits for is near
    let z = [0f32; LANES];
    let (mut energy, mut up, mut am) = (z, z, z);
    for j in 0..LANES {
        let far = b.meas[j] - b.lev0[j];
        let far = if far > limit { limit } else { far };
        let far = if far < -limit { -limit } else { far };
        energy[j] = var[j] * x.energy[j];
        up[j] = energy[j] / (energy[j] + CURVE) * far;
    }
    for j in 0..LANES {
        am[j] = b.a0[j] * exp(up[j] * DB);
    }
    let (mut lost, mut g, mut on, mut new) = (z, z, z, z);
    for j in 0..LANES {
        let power = am[j] * am[j];
        let q = 1.0 / (1.0 + c.evm * power * b.iv[j]);
        g[j] = 2.0 * am[j] * q;
        lost[j] = power * b.l[j] * q;
    }
    for j in 0..LANES {
        let (zr, zi) = (g[j] * b.r[j] + x.kr[j], g[j] * b.i[j] + x.ki[j]);
        on[j] = (zr * zr + zi * zi).sqrt();
        new[j] = g[j] * b.ax[j];
    }
    // the phase goes on, or it starts anew
    let (mut on_b, mut new_b) = (z, z);
    for j in 0..LANES {
        on_b[j] = bessel(on[j]) * x.reference[j];
        new_b[j] = bessel(new[j]);
    }
    let (mut best, mut best_b, mut old) = (z, z, z);
    for j in 0..LANES {
        let (on, new) = (on[j] - x.k[j] + c.ln_old, new[j] + c.ln_new);
        let is_old = 2.0 * (on - new) >= ln_rough(on_b[j]) - ln_rough(new_b[j]);
        best[j] = if is_old { on } else { new };
        best_b[j] = if is_old { on_b[j] } else { new_b[j] };
        old[j] = if is_old { 1.0 } else { 0.0 };
    }
    for j in 0..LANES {
        best_b[j] = ln_near(best_b[j] * (1.0 + energy[j] / CURVE));
    }
    let mut ll = z;
    for j in 0..LANES {
        ll[j] = best[j] - lost[j] - up[j] * up[j] / (2.0 * var[j]) - 0.5 * best_b[j] + chance;
    }
    [ll, up, g, old]
}

/// Evidence for the marks of a block, with the level moved from that of the hypothesis towards the measured one. `jump` = whether
/// the level may have jumped; it does so only by more than 3 dB.
pub(super) fn evaluate(b: &mut Block, c: &Law, jump: bool) {
    let z = [0f32; LANES];
    let mut x = Before {
        energy: z,
        kr: z,
        ki: z,
        k: z,
        reference: z,
    };
    let mut var = z;
    for j in 0..LANES {
        let a2 = b.a0[j] * b.a0[j];
        let e = a2 * b.l[j] / (1.0 + c.evm * a2 * b.iv[j]);
        x.energy[j] = if e > 1e-9 { e } else { 1e-9 };
        let left = 1.0 / (1.0 + b.k0[j] * c.phase * (b.gap[j] + 0.5 * b.dur[j]));
        x.kr[j] = b.kr0[j] * left;
        x.ki[j] = b.ki0[j] * left;
        x.k[j] = b.k0[j] * left;
        x.reference[j] = 1.0 / bessel(x.k[j]);
        var[j] = c.level * (b.gap[j] + 0.05) + c.level_var;
    }
    let stay = moved(b, c, &x, &var, c.ln_stay, 12.0);
    // a level that is near the expected one has not jumped
    let jump = if jump {
        moved(b, c, &x, &[c.v_jump; LANES], c.ln_jump, 24.0)
    } else {
        [[NOTHING; LANES]; 4]
    };
    for j in 0..LANES {
        let far = (b.meas[j] - b.lev0[j]).abs();
        let jumps = (far > 3.0) & (jump[0][j] > stay[0][j]);
        let pick = |k: usize| if jumps { jump[k][j] } else { stay[k][j] };
        let (ll, up, g, old) = (pick(0), pick(1), pick(2), pick(3));
        // a mark that is not heard at all leaves the level and the phase as they were
        let gone = ll < c.least;
        b.ll[j] = if gone { c.least } else { ll };
        b.lev[j] = b.lev0[j] + if gone { 0.0 } else { up };
        b.kr[j] = if gone {
            x.kr[j]
        } else {
            g * b.r[j] + old * x.kr[j]
        };
        b.ki[j] = if gone {
            x.ki[j]
        } else {
            g * b.i[j] + old * x.ki[j]
        };
    }
}

/// How exactly the level is known where it is known in advance: 1 / variance of the ln of the amplitude.
const SURE: f32 = 16.8;

/// Evidence for marks with a level that is known in advance, up to a deviation of the amplitude that suits the mark: `re`, `im`
/// = its correlation with the tone at the expected amplitude, `energy` = its energy there.
#[inline(always)]
pub(super) fn known(re: f32, im: f32, energy: f32) -> f32 {
    let s = (re * re + im * im).sqrt();
    let need = 2.0 * energy + SURE;
    let f = (s + SURE) / need;
    let f = if f < 0.6 { 0.6 } else { f };
    let f = if f > 1.6 { 1.6 } else { f };
    let x = f * s;
    x - f * f * energy
        - 0.5 * SURE * (f - 1.0) * (f - 1.0)
        - 0.5 * ln_near(bessel(x) * need * (1.0 / SURE))
}

/// A score that no hypothesis has.
pub(super) const NOTHING: f32 = -1e30;

/// The largest sum of two values at the same place, `NOTHING` when there is none.
#[inline]
pub(super) fn largest_sum(a: &[f32], b: &[f32]) -> f32 {
    const N: usize = 8;
    let larger = |x: f32, y: f32| if x > y { x } else { y };
    let ((a, a_rest), (b, b_rest)) = (a.as_chunks::<N>(), b.as_chunks::<N>());
    let mut top = [NOTHING; N];
    for (a, b) in a.iter().zip(b) {
        for j in 0..N {
            top[j] = larger(a[j] + b[j], top[j]);
        }
    }
    let rest = a_rest.iter().zip(b_rest).map(|(a, b)| a + b);
    top.into_iter().chain(rest).fold(NOTHING, larger)
}

/// `ln(e^a + e^b)`.
#[inline]
pub(super) fn log_add(a: f32, b: f32) -> f32 {
    let (x, y) = if a > b { (a, b) } else { (b, a) };
    x + ln_near(1.0 + exp(y - x))
}

/// The last place at which the sum of two values is `sum`.
#[inline]
pub(super) fn last_place(a: &[f32], b: &[f32], sum: f32) -> Option<usize> {
    a.iter().zip(b).rposition(|(a, b)| a + b == sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn functions_match_the_exact_ones() {
        for k in -200..200 {
            let x = 10f32.powf(k as f32 / 10.0);
            assert!((ln_near(x) - x.ln()).abs() < 4e-5, "ln {x}");
            assert!((ln_rough(x) - x.ln()).abs() < 0.04, "ln {x}");
            let y = k as f32 / 5.0;
            assert!((exp(y) / y.exp() - 1.0).abs() < 1e-5, "exp {y}");
            let z = 10f64.powf(f64::from(k) / 60.0);
            let i0 = ln_i0_f64(z);
            let near = z as f32 - 0.5 * ln_near(bessel(z as f32));
            assert!((f64::from(near) - i0).abs() < 0.006, "I0 {z}");
        }
        assert!(exp(-1e9) < 1e-37 && exp(1e9).is_finite());
    }

    #[test]
    fn the_whole_part_of_the_exponent_is_rounded_down() {
        // the same steps with `floor`
        let slow = |x: f32| {
            let n = (x * std::f32::consts::LOG2_E + 0.5).floor();
            (n, f32::from_bits(((n as i32 + 127) << 23) as u32))
        };
        for k in 0..175_000 {
            let x = -87.0 + k as f32 * 1e-3;
            let v = x * std::f32::consts::LOG2_E + 0.5;
            let t = (v + 12_582_912.0) - 12_582_912.0;
            let n = if t > v { t - 1.0 } else { t };
            let two =
                f32::from_bits(((n + 12_582_912.0).to_bits() << 23).wrapping_add(0x3f80_0000));
            assert_eq!((n.to_bits(), two), (slow(x).0.to_bits(), slow(x).1), "{x}");
        }
    }

    const LAW: Law = Law {
        phase: 3.0,
        level: 8.0,
        evm: 0.05,
        least: -6.0,
        level_var: 1.0,
        v_jump: 40.0,
        ln_stay: -0.051_293_3,
        ln_jump: -2.995_732_3,
        ln_old: -0.051_293_3,
        ln_new: -2.995_732_3,
    };

    /// The evidence of the mark at one place, by the plain formulas: what `moved` has to give bit by bit.
    fn moved_one(b: &Block, x: &Before, j: usize, var: f32, limit: f32) -> [f32; 4] {
        let (c, curve) = (&LAW, 37.7);
        let far = (b.meas[j] - b.lev0[j]).min(limit).max(-limit);
        let ve = var * x.energy[j];
        let up = ve / (ve + curve) * far;
        let am = b.a0[j] * exp(up * (std::f32::consts::LN_10 / 20.0));
        let power = am * am;
        let q = 1.0 / (1.0 + c.evm * power * b.iv[j]);
        let g = 2.0 * am * q;
        let (zr, zi) = (g * b.r[j] + x.kr[j], g * b.i[j] + x.ki[j]);
        let z = (zr * zr + zi * zi).sqrt();
        let (on, on_b) = (z - x.k[j] + c.ln_old, bessel(z) * x.reference[j]);
        let (new, new_b) = (g * b.ax[j] + c.ln_new, bessel(g * b.ax[j]));
        let old = 2.0 * (on - new) >= ln_rough(on_b) - ln_rough(new_b);
        let (best, best_b) = if old { (on, on_b) } else { (new, new_b) };
        let ll = best
            - power * b.l[j] * q
            - up * up / (2.0 * var)
            - 0.5 * ln_near(best_b * (1.0 + ve / curve))
            + 0.25;
        [ll, up, g, if old { 1.0 } else { 0.0 }]
    }

    #[test]
    fn the_evidence_of_a_block_is_that_of_each_mark_at_any_place() {
        let mut rng = cw_core::rng::Rng::from_seed(34);
        let (mut went_on, mut anew, mut far) = (0, 0, 0);
        for _ in 0..200 {
            let mut any =
                |from: f64, to: f64| -> V { std::array::from_fn(|_| rng.range(from, to) as f32) };
            let mut b = Block {
                r: any(-300.0, 300.0),
                i: any(-300.0, 300.0),
                l: any(1.0, 3e5),
                iv: any(1.0, 1e4),
                meas: any(-70.0, -20.0),
                lev0: any(-50.0, -30.0),
                ..Block::default()
            };
            b.a0 = b.lev0.map(|x| 10f32.powf(x / 20.0));
            b.ax = std::array::from_fn(|j| b.r[j].hypot(b.i[j]));
            let mut x = Before {
                energy: any(0.0, 100.0),
                kr: any(-20.0, 20.0),
                ki: any(-20.0, 20.0),
                k: any(0.0, 0.0),
                reference: any(0.05, 1.0),
            };
            x.k = std::array::from_fn(|j| x.kr[j].hypot(x.ki[j]));
            let mut var = any(0.1, 40.0);
            for shift in 0..LANES {
                let all = moved(&b, &LAW, &x, &var, 0.25, 12.0);
                for j in 0..LANES {
                    let one = moved_one(&b, &x, j, var[j], 12.0);
                    let block = all.map(|o| o[j].to_bits());
                    assert_eq!(block, one.map(f32::to_bits), "{shift} {j}");
                    went_on += usize::from(one[3] > 0.5);
                    anew += usize::from(one[3] < 0.5);
                    far += usize::from((b.meas[j] - b.lev0[j]).abs() > 12.0);
                }
                // the same marks, each one place further
                let fields = [
                    &mut b.r,
                    &mut b.i,
                    &mut b.ax,
                    &mut b.l,
                    &mut b.iv,
                    &mut b.meas,
                ];
                let more = [
                    &mut b.lev0,
                    &mut b.a0,
                    &mut x.energy,
                    &mut x.kr,
                    &mut x.ki,
                    &mut x.k,
                ];
                for o in fields.into_iter().chain(more) {
                    o.rotate_right(1);
                }
                x.reference.rotate_right(1);
                var.rotate_right(1);
            }
        }
        // every branch was taken many times
        assert!(
            went_on > 1000 && anew > 1000 && far > 1000,
            "{went_on} {anew} {far}"
        );
    }

    #[test]
    fn a_mark_hidden_by_a_fade_costs_at_most_the_limit() {
        // lane 0: nothing is heard where a mark of level -40 dB is expected; lane 1: the mark is there
        let mut b = Block::default();
        for (j, heard) in [(0, 1e-6), (1, 1.0f32)] {
            (b.l[j], b.iv[j]) = (50.0 / 1e-5, 1e5);
            (b.lev0[j], b.a0[j]) = (-40.0, 0.01);
            (b.r[j], b.ax[j]) = (0.01 * heard * b.l[j], 0.01 * heard * b.l[j]);
            b.meas[j] = -40.0 + 20.0 * heard.log10();
            (b.dur[j], b.gap[j]) = (0.1, 0.05);
        }
        let mut free = b.clone();
        let limitless = Law {
            least: -1e30,
            ..LAW
        };
        evaluate(&mut free, &limitless, false);
        evaluate(&mut b, &LAW, false);
        assert!(free.ll[0] < -12.0 && (b.ll[0] + 6.0).abs() < 1e-6);
        assert!((b.lev[0] + 40.0).abs() < 1e-6, "the level stays");
        assert!(b.ll[1] > 50.0 && (b.ll[1] - free.ll[1]).abs() < 1e-6);
    }

    #[test]
    fn a_mark_in_phase_has_more_evidence_than_one_out_of_phase() {
        let mut b = Block::default();
        for (j, sign) in [(0, 1.0), (1, -1.0)] {
            (b.l[j], b.iv[j]) = (50.0 / 1e-4, 1e4);
            (b.lev0[j], b.a0[j], b.meas[j]) = (-40.0, 0.01, -40.0);
            (b.r[j], b.ax[j]) = (sign * 0.01 * b.l[j], 0.01 * b.l[j]);
            (b.kr0[j], b.k0[j]) = (20.0, 20.0);
            (b.dur[j], b.gap[j]) = (0.1, 0.04);
        }
        evaluate(&mut b, &LAW, false);
        assert!(b.ll[0] > b.ll[1] + 1.0, "{} {}", b.ll[0], b.ll[1]);
        // the reference grows with the mark in phase and starts anew with the other one
        assert!(b.kr[0] > 60.0 && b.kr[1] < 0.0);
    }

    #[test]
    fn a_level_jumps_only_where_it_is_allowed_and_worth_it() {
        // marks as loud as expected, and 12 dB louder
        let mut b = Block::default();
        for (j, louder) in [(0, 1.0f32), (1, 4.0)] {
            (b.l[j], b.iv[j]) = (50.0 / 1e-3, 1e3);
            (b.lev0[j], b.a0[j]) = (-40.0, 0.01);
            (b.r[j], b.ax[j]) = (0.01 * louder * b.l[j], 0.01 * louder * b.l[j]);
            b.meas[j] = -40.0 + 20.0 * louder.log10();
            (b.dur[j], b.gap[j]) = (0.1, 0.05);
        }
        let mut calm = b.clone();
        evaluate(&mut calm, &LAW, false);
        evaluate(&mut b, &LAW, true);
        assert!((b.ll[0] - calm.ll[0]).abs() < 1e-4);
        assert!(b.ll[1] > calm.ll[1] + 5.0, "{} {}", b.ll[1], calm.ll[1]);
        let (now, before) = (b.lev[1], calm.lev[1]);
        assert!(now > before && now < -27.0, "{now} {before}");
    }

    #[test]
    fn a_known_level_fits_marks_near_it() {
        // a mark at the expected amplitude, one at half of it, nothing, and one far too strong
        let at = |heard: f32| known(2.0 * 100.0 * heard, 0.0, 100.0);
        assert!(at(1.0) > 90.0 && at(1.0) < 100.0, "{}", at(1.0));
        assert!(at(0.5) < 20.0 && at(0.0) < -30.0);
        // the phase does not matter, and the amplitude may be a little off
        assert!((known(0.0, -200.0, 100.0) - at(1.0)).abs() < 1e-3);
        assert!(at(1.2) > at(1.0) && at(4.0) < 1.6 * 2.0 * 400.0);
    }

    #[test]
    fn two_scores_are_added_as_chances() {
        for (a, b) in [(0.0f32, 0.0f32), (5.0, 4.0), (-3.0, 7.5), (900.0, 880.0)] {
            let exact = f64::from(a.max(b)) + (-f64::from((a - b).abs())).exp().ln_1p();
            assert!((f64::from(log_add(a, b)) - exact).abs() < 1e-4, "{a} {b}");
            assert!((log_add(a, b) - log_add(b, a)).abs() < 1e-4);
        }
        // a score that no hypothesis has adds nothing
        assert!((log_add(7.0, NOTHING) - 7.0).abs() < 1e-6);
    }

    #[test]
    fn the_largest_sum_and_its_last_place() {
        let a: Vec<f32> = (0..37).map(|k| ((k * 7) % 11) as f32).collect();
        let b: Vec<f32> = (0..37).map(|k| ((k * 5) % 13) as f32).collect();
        for n in 0..a.len() {
            let (a, b) = (&a[..n], &b[..n]);
            let sums = || a.iter().zip(b).map(|(a, b)| a + b);
            let top = largest_sum(a, b);
            let most = sums().fold(NOTHING, f32::max);
            assert!((top - most).abs() <= 1e-6 * most.abs());
            let near = |s: f32| (s - top).abs() < 1e-6;
            assert_eq!(last_place(a, b, top), sums().rposition(near));
        }
        assert_eq!(last_place(&[1.0], &[1.0], 3.0), None);
    }
}
