//! Deterministic pseudo-random (`PCG64` with `O(log N)` skip-ahead), quasi-random (`Sobol` with
//! Joe–Kuo direction numbers), AS241 inverse normal CDF, and Brownian-bridge path construction
//! (`CO03`).

use crate::{Error, Result};

const PCG_MULTIPLIER: u128 = 0x2360_ed05_1fc6_5da4_4385_df64_9fcc_f645;
const PCG_DEFAULT_INC: u128 = 0x5851_f42d_4c95_7f2d_1405_7b7e_f767_814f;

/// Deterministic 128-bit `PCG-XSL-RR` pseudo-random generator with exact `O(log delta)` jump-ahead.
///
/// Using [`Pcg64::for_path`] or [`Pcg64::advance`] guarantees that path `k` receives the exact same
/// random-number subsequence whether paths are simulated sequentially in WebAssembly or in parallel
/// across native Rayon worker threads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pcg64 {
    state: u128,
    inc: u128,
}

impl Pcg64 {
    /// Seeds a generator from a 64-bit `seed` and 64-bit `stream` selector.
    pub fn new(seed: u64, stream: u64) -> Self {
        let inc = (u128::from(stream) << 1) | 1 | (PCG_DEFAULT_INC & !u128::from(u64::MAX));
        let mut rng = Self { state: 0, inc };
        let _ = rng.next_u64();
        rng.state = rng.state.wrapping_add(u128::from(seed));
        let _ = rng.next_u64();
        rng
    }

    /// Creates an independent, reproducible generator for Monte Carlo `path_index` by advancing a
    /// master `(seed, 0)` stream by `(path_index as u128) * (draws_per_path as u128)` steps.
    pub fn for_path(seed: u64, path_index: u64, draws_per_path: usize) -> Self {
        let mut rng = Self::new(seed, 0);
        let offset = u128::from(path_index).saturating_mul(draws_per_path as u128);
        rng.advance(offset);
        rng
    }

    /// Advances the internal 128-bit LCG state by `delta` steps in `O(log delta)` time (Brown 1994).
    pub fn advance(&mut self, mut delta: u128) {
        let mut cur_mult = PCG_MULTIPLIER;
        let mut cur_plus = self.inc;
        let mut acc_mult: u128 = 1;
        let mut acc_plus: u128 = 0;
        while delta > 0 {
            if (delta & 1) != 0 {
                acc_mult = acc_mult.wrapping_mul(cur_mult);
                acc_plus = acc_plus.wrapping_mul(cur_mult).wrapping_add(cur_plus);
            }
            cur_plus = cur_mult.wrapping_add(1).wrapping_mul(cur_plus);
            cur_mult = cur_mult.wrapping_mul(cur_mult);
            delta >>= 1;
        }
        self.state = acc_mult.wrapping_mul(self.state).wrapping_add(acc_plus);
    }

    /// Returns the next uniformly distributed `u64` via `XSL-RR` output permutation.
    pub fn next_u64(&mut self) -> u64 {
        let old = self.state;
        self.state = old.wrapping_mul(PCG_MULTIPLIER).wrapping_add(self.inc);
        let xorshifted = ((old >> 64) ^ old) as u64;
        let rot = (old >> 122) as u32;
        xorshifted.rotate_right(rot)
    }

    /// Returns a uniform `f64` strictly inside `(0, 1)` (`(u53 + 0.5) * 2^-53`) suitable for
    /// `inverse_normal_cdf` without `0.0` or `1.0` boundary singularities.
    pub fn next_open_u01(&mut self) -> f64 {
        let u53 = self.next_u64() >> 11;
        (u53 as f64 + 0.5) * (1.0 / ((1_u64 << 53) as f64))
    }

    /// Returns a standard normal `N(0, 1)` variate via AS241 inversion of [`Self::next_open_u01`].
    pub fn next_standard_normal(&mut self) -> f64 {
        inverse_normal_cdf_unchecked(self.next_open_u01())
    }

    /// Fills `out` with independent standard normal `N(0, 1)` variates.
    pub fn fill_standard_normals(&mut self, out: &mut [f64]) {
        for slot in out {
            *slot = self.next_standard_normal();
        }
    }
}

/// Wichura (1988) Algorithm AS241 rational approximation of the standard normal quantile
/// `Phi^-1(p)` polished with one Halley step (`< 1e-16` accuracy across `(0, 1)`).
///
/// # Errors
///
/// Returns [`Error::InvalidDomain`] if `p` is not strictly inside `(0.0, 1.0)`.
pub fn inverse_normal_cdf(p: f64) -> Result<f64> {
    if !p.is_finite() || p <= 0.0 || p >= 1.0 {
        return Err(Error::InvalidDomain(format!(
            "inverse_normal_cdf requires p in (0, 1), found {p}"
        )));
    }
    Ok(inverse_normal_cdf_unchecked(p))
}

fn inverse_normal_cdf_unchecked(p: f64) -> f64 {
    let q = p - 0.5;
    if q.abs() <= 0.425 {
        let r = 0.180625 - q * q;
        let num = (((((((2.509_080_928_730_122_7e3 * r + 3.343_057_558_358_813e4) * r
            + 6.726_577_092_700_87e4)
            * r
            + 4.592_195_393_154_987e4)
            * r
            + 1.373_169_376_550_946e4)
            * r
            + 1.971_590_950_306_551_4e3)
            * r
            + 1.331_416_678_917_843_8e2)
            * r
            + 3.387_132_872_796_366_6)
            * q;
        let den = ((((((5.226_495_278_852_854e3 * r + 2.872_908_573_572_194_3e4) * r
            + 3.930_789_580_009_271e4)
            * r
            + 2.121_379_430_158_659_6e4)
            * r
            + 5.394_196_021_424_751e3)
            * r
            + 6.871_870_074_920_579e2)
            * r
            + 4.231_333_070_160_091e1)
            * r
            + 1.0;
        num / den
    } else {
        let tail = if q < 0.0 { p } else { 1.0 - p };
        let r = (-libm::log(tail)).sqrt();
        let val = if r <= 5.0 {
            let s = r - 1.6;
            let num = ((((((7.745_450_142_783_414e-4 * s + 2.272_384_498_926_918_4e-2) * s
                + 2.417_807_251_774_506e-1)
                * s
                + 1.270_458_252_452_368_4)
                * s
                + 3.647_848_324_763_204_6)
                * s
                + 5.769_497_221_460_691)
                * s
                + 4.630_337_846_156_546)
                * s
                + 1.423_437_110_749_683_6;
            let den = ((((((1.050_750_071_644_416_8e-9 * s + 5.475_938_084_995_345e-4) * s
                + 1.519_866_656_361_645_7e-2)
                * s
                + 1.481_039_764_274_800_7e-1)
                * s
                + 6.897_673_349_851_00e-1)
                * s
                + 1.676_384_830_183_803_8)
                * s
                + 2.053_191_626_637_759)
                * s
                + 1.0;
            num / den
        } else {
            let s = r - 5.0;
            let num = ((((((2.010_334_399_292_288e-7 * s + 2.711_555_568_743_487_6e-5) * s
                + 1.242_660_947_388_078_4e-3)
                * s
                + 2.653_218_952_657_612_3e-2)
                * s
                + 2.965_605_718_285_049e-1)
                * s
                + 1.784_826_539_917_291_3)
                * s
                + 5.463_784_911_164_114)
                * s
                + 6.657_904_643_501_103;
            let den = ((((((2.044_263_103_389_939_8e-15 * s + 1.421_511_758_316_446e-7) * s
                + 1.846_318_317_510_054_7e-5)
                * s
                + 7.868_691_311_456_133e-4)
                * s
                + 1.487_536_129_085_061_5e-2)
                * s
                + 1.369_298_809_227_358e-1)
                * s
                + 5.998_322_065_558_88e-1)
                * s
                + 1.0;
            num / den
        };
        if q < 0.0 { -val } else { val }
    }
}

/// Joe & Kuo (2008, `new-joe-kuo-6.21201`) primitive polynomials `(s, a, initial_m)` for
/// dimensions `2..=64` (dimension `1` uses van der Corput `m_i = 1`).
const JOE_KUO_64: &[(u32, u32, &[u32])] = &[
    (1, 0, &[1]),
    (2, 1, &[1, 3]),
    (3, 1, &[1, 3, 1]),
    (3, 2, &[1, 1, 1]),
    (4, 1, &[1, 1, 3, 3]),
    (4, 4, &[1, 3, 5, 13]),
    (5, 2, &[1, 1, 5, 5, 17]),
    (5, 4, &[1, 1, 5, 5, 5]),
    (5, 7, &[1, 1, 7, 11, 19]),
    (5, 11, &[1, 1, 5, 1, 1]),
    (5, 13, &[1, 1, 1, 3, 11]),
    (5, 14, &[1, 3, 5, 5, 31]),
    (6, 1, &[1, 3, 3, 9, 7, 49]),
    (6, 13, &[1, 1, 1, 15, 21, 21]),
    (6, 16, &[1, 3, 1, 13, 27, 49]),
    (6, 19, &[1, 1, 1, 15, 7, 5]),
    (6, 22, &[1, 3, 1, 15, 13, 25]),
    (6, 25, &[1, 1, 5, 5, 19, 61]),
    (7, 1, &[1, 3, 7, 11, 23, 15, 103]),
    (7, 4, &[1, 3, 7, 13, 13, 15, 69]),
    (7, 7, &[1, 1, 3, 13, 7, 35, 63]),
    (7, 8, &[1, 3, 5, 9, 1, 25, 53]),
    (7, 14, &[1, 3, 1, 13, 9, 35, 107]),
    (7, 19, &[1, 3, 1, 5, 27, 61, 31]),
    (7, 21, &[1, 1, 5, 11, 19, 41, 61]),
    (7, 28, &[1, 3, 5, 3, 3, 13, 69]),
    (7, 31, &[1, 1, 7, 13, 1, 19, 1]),
    (7, 32, &[1, 3, 7, 5, 13, 19, 59]),
    (7, 37, &[1, 1, 3, 9, 25, 29, 41]),
    (7, 41, &[1, 3, 5, 13, 23, 1, 55]),
    (7, 42, &[1, 3, 7, 3, 13, 59, 17]),
    (7, 50, &[1, 1, 5, 13, 19, 51, 93]),
    (7, 55, &[1, 1, 1, 9, 9, 57, 43]),
    (7, 56, &[1, 3, 3, 13, 15, 29, 33]),
    (7, 59, &[1, 1, 7, 7, 23, 3, 35]),
    (7, 62, &[1, 3, 7, 5, 7, 11, 113]),
    (8, 14, &[1, 1, 5, 3, 15, 19, 61, 131]),
    (8, 21, &[1, 1, 7, 11, 21, 55, 103, 115]),
    (8, 22, &[1, 3, 7, 1, 19, 35, 75, 181]),
    (8, 38, &[1, 1, 3, 7, 15, 47, 71, 241]),
    (8, 47, &[1, 3, 1, 15, 29, 15, 99, 75]),
    (8, 49, &[1, 1, 3, 11, 19, 33, 11, 165]),
    (8, 50, &[1, 3, 5, 7, 9, 11, 99, 203]),
    (8, 52, &[1, 1, 7, 5, 13, 19, 85, 105]),
    (8, 56, &[1, 3, 3, 9, 29, 31, 41, 165]),
    (8, 67, &[1, 1, 5, 7, 21, 39, 53, 239]),
    (8, 70, &[1, 3, 1, 9, 17, 45, 71, 219]),
    (8, 84, &[1, 1, 7, 15, 29, 15, 113, 199]),
    (8, 97, &[1, 3, 5, 13, 11, 41, 63, 215]),
    (8, 103, &[1, 1, 3, 3, 13, 55, 95, 141]),
    (8, 115, &[1, 3, 7, 9, 3, 29, 51, 209]),
    (8, 122, &[1, 1, 5, 13, 11, 43, 81, 185]),
    (9, 8, &[1, 3, 5, 11, 25, 39, 97, 149, 311]),
    (9, 13, &[1, 1, 7, 5, 21, 29, 83, 181, 405]),
    (9, 16, &[1, 3, 3, 13, 17, 49, 77, 233, 355]),
    (9, 22, &[1, 1, 1, 9, 27, 53, 105, 173, 471]),
    (9, 25, &[1, 3, 7, 7, 13, 35, 69, 219, 389]),
    (9, 35, &[1, 1, 5, 15, 19, 41, 91, 157, 433]),
    (9, 47, &[1, 3, 1, 3, 23, 59, 113, 197, 297]),
    (9, 52, &[1, 1, 3, 11, 15, 25, 73, 245, 369]),
    (9, 55, &[1, 3, 5, 5, 29, 45, 89, 165, 449]),
    (9, 59, &[1, 1, 7, 13, 9, 31, 101, 209, 333]),
    (9, 62, &[1, 3, 3, 7, 21, 51, 65, 189, 417]),
];

/// Low-discrepancy 32-bit Sobol quasi-random generator with Joe–Kuo direction numbers (`1..=64`
/// dimensions), stateless `O(1)` Gray-code random access (`point_at`), and optional digital XOR
/// scrambling (`CO03`).
#[derive(Debug, Clone)]
pub struct SobolGenerator {
    dimension: usize,
    direction_numbers: Vec<[u32; 32]>,
    digital_shifts: Vec<u32>,
    next_index: u64,
}

impl SobolGenerator {
    /// Maximum supported dimension (`64`).
    pub const MAX_DIMENSION: usize = 64;

    /// Constructs an unscrambled Sobol generator starting at index `1` (skipping the origin `0`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if `dimension == 0` or `dimension > 64`.
    pub fn new(dimension: usize) -> Result<Self> {
        Self::with_scramble(dimension, None)
    }

    /// Constructs a Sobol generator with optional seeded digital XOR scrambling.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if `dimension == 0` or `dimension > 64`.
    pub fn with_scramble(dimension: usize, scramble_seed: Option<u64>) -> Result<Self> {
        if dimension == 0 || dimension > Self::MAX_DIMENSION {
            return Err(Error::InvalidInput(format!(
                "SobolGenerator dimension must lie in 1..={}, found {dimension}",
                Self::MAX_DIMENSION
            )));
        }
        let mut direction_numbers = Vec::with_capacity(dimension);
        // Dimension 0: van der Corput `v[i] = 1 << (31 - i)`
        let mut v0 = [0_u32; 32];
        for (i, slot) in v0.iter_mut().enumerate() {
            *slot = 1_u32 << (31 - i);
        }
        direction_numbers.push(v0);

        for dim_idx in 1..dimension {
            let &(s, a, m_init) = JOE_KUO_64
                .get(dim_idx - 1)
                .ok_or_else(|| Error::InvalidInput("missing Joe-Kuo direction numbers".into()))?;
            let s_usize = s as usize;
            let mut v = [0_u32; 32];
            for i in 0..s_usize {
                v[i] = m_init[i] << (31 - i);
            }
            for i in s_usize..32 {
                let mut val = v[i - s_usize] ^ (v[i - s_usize] >> s);
                for k in 1..s_usize {
                    if ((a >> (s_usize - 1 - k)) & 1) != 0 {
                        val ^= v[i - k];
                    }
                }
                v[i] = val;
            }
            direction_numbers.push(v);
        }

        let digital_shifts = match scramble_seed {
            Some(seed) => {
                let mut rng = Pcg64::new(seed, 0x0005_0B01_u64);
                (0..dimension).map(|_| rng.next_u64() as u32).collect()
            }
            None => vec![0_u32; dimension],
        };

        Ok(Self {
            dimension,
            direction_numbers,
            digital_shifts,
            next_index: 1,
        })
    }

    /// Dimensionality of each generated quasi-random vector.
    pub fn dimension(&self) -> usize {
        self.dimension
    }

    /// Stateless `O(1)` lookup writing point `index` (`>= 1` recommended) in `(0, 1)^d` into `out`.
    ///
    /// Because `point_at` is pure and stateless, parallel native threads and sequential WASM loops
    /// produce bit-identical Sobol points for every `index`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if `out.len() != self.dimension` or `index > u32::MAX`.
    pub fn point_at(&self, index: u64, out: &mut [f64]) -> Result<()> {
        if out.len() != self.dimension {
            return Err(Error::InvalidInput(
                "Sobol output slice length does not match generator dimension".into(),
            ));
        }
        let idx32 = u32::try_from(index).map_err(|_| {
            Error::InvalidInput("Sobol point index exceeds 32-bit Gray-code period".into())
        })?;
        let gray = idx32 ^ (idx32 >> 1);
        let scale = 1.0 / ((1_u64 << 32) as f64);
        for (d, slot) in out.iter_mut().enumerate().take(self.dimension) {
            let dirs = &self.direction_numbers[d];
            let mut x = self.digital_shifts[d];
            let mut g = gray;
            let mut bit = 0_usize;
            while g != 0 {
                if (g & 1) != 0 {
                    x ^= dirs[bit];
                }
                g >>= 1;
                bit += 1;
            }
            *slot = (f64::from(x) + 0.5) * scale;
        }
        Ok(())
    }

    /// Stateless `O(1)` lookup writing standard normal `N(0, 1)^d` variates for `index` into `out`.
    ///
    /// # Errors
    ///
    /// Propagates dimension or index errors from [`Self::point_at`].
    pub fn normal_point_at(&self, index: u64, out: &mut [f64]) -> Result<()> {
        self.point_at(index, out)?;
        for val in out {
            *val = inverse_normal_cdf_unchecked(*val);
        }
        Ok(())
    }

    /// Advances the internal cursor and writes the next uniform `(0, 1)^d` point into `out`.
    ///
    /// # Errors
    ///
    /// Propagates errors from [`Self::point_at`].
    pub fn next_point(&mut self, out: &mut [f64]) -> Result<()> {
        let idx = self.next_index;
        self.point_at(idx, out)?;
        self.next_index = self.next_index.saturating_add(1);
        Ok(())
    }

    /// Skips the sequential cursor directly to `index` (`>= 1`).
    pub fn skip_to(&mut self, index: u64) {
        self.next_index = index.max(1);
    }
}

#[derive(Debug, Clone, Copy)]
struct BridgeStep {
    target_idx: usize,
    left_idx: Option<usize>,
    right_idx: usize,
    left_weight: f64,
    right_weight: f64,
    sigma: f64,
}

/// Exact Brownian-bridge path constructor mapping ordered standard-normal draws (such as leading
/// [`SobolGenerator`] dimensions) onto Wiener increments `dW_1, ..., dW_m` over arbitrary strictly
/// increasing grid times `0 < t_1 < ... < t_m` (`CO03`).
///
/// Draw `0` sets the terminal value `W(t_m) = sqrt(t_m) * Z_0`, draw `1` bisects `[0, t_m]`, and
/// subsequent draws bisect sub-intervals in breadth-first order so low-index Sobol coordinates
/// capture the dominant global modes of the Brownian path.
#[derive(Debug, Clone)]
pub struct BrownianBridge {
    times: Vec<f64>,
    steps: Vec<BridgeStep>,
}

impl BrownianBridge {
    /// Precomputes the Brownian-bridge bisection schedule for strictly ascending positive `times`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if `times` is empty, contains non-positive/non-finite times,
    /// or is not strictly increasing.
    pub fn new(times: Vec<f64>) -> Result<Self> {
        if times.is_empty()
            || times.iter().any(|t| !t.is_finite() || *t <= 0.0)
            || times.windows(2).any(|w| w[0] >= w[1])
        {
            return Err(Error::InvalidInput(
                "BrownianBridge requires non-empty strictly increasing positive times".into(),
            ));
        }
        let m = times.len();
        let mut steps = Vec::with_capacity(m);
        // Step 0: terminal time `m - 1`
        steps.push(BridgeStep {
            target_idx: m - 1,
            left_idx: None,
            right_idx: m - 1,
            left_weight: 0.0,
            right_weight: 0.0,
            sigma: times[m - 1].sqrt(),
        });

        // Breadth-first bisection of `(opt_left, right)` intervals containing interior points
        let mut queue = std::collections::VecDeque::new();
        if m > 1 {
            queue.push_back((None, m - 1));
        }
        while let Some((left_opt, right_idx)) = queue.pop_front() {
            let first_interior = left_opt.map_or(0, |l| l + 1);
            if first_interior >= right_idx {
                continue;
            }
            let mid_idx = first_interior + (right_idx - 1 - first_interior) / 2;
            let t_left = left_opt.map_or(0.0, |l| times[l]);
            let t_mid = times[mid_idx];
            let t_right = times[right_idx];
            let dt_total = t_right - t_left;
            let dt_left = t_mid - t_left;
            let dt_right = t_right - t_mid;
            let left_weight = dt_right / dt_total;
            let right_weight = dt_left / dt_total;
            let sigma = (dt_left * dt_right / dt_total).max(0.0).sqrt();
            steps.push(BridgeStep {
                target_idx: mid_idx,
                left_idx: left_opt,
                right_idx,
                left_weight,
                right_weight,
                sigma,
            });
            if first_interior < mid_idx {
                queue.push_back((left_opt, mid_idx));
            }
            if mid_idx + 1 < right_idx {
                queue.push_back((Some(mid_idx), right_idx));
            }
        }

        Ok(Self { times, steps })
    }

    /// Number of time steps `m`.
    pub fn len(&self) -> usize {
        self.times.len()
    }

    /// Whether the bridge has zero steps (always `false` for valid bridges).
    pub fn is_empty(&self) -> bool {
        self.times.is_empty()
    }

    /// Simulation times `t_1 < ... < t_m`.
    pub fn times(&self) -> &[f64] {
        &self.times
    }

    /// Transforms `normals` (`N(0, 1)^m`) into independent Wiener increments
    /// `out_increments[k] = W(t_{k+1}) - W(t_k)` (`W(0) = 0`, `Var(dW_k) = t_{k+1} - t_k`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if `normals` or `out_increments` has length `!= self.len()`.
    pub fn build_increments(&self, normals: &[f64], out_increments: &mut [f64]) -> Result<()> {
        let m = self.times.len();
        if normals.len() != m || out_increments.len() != m {
            return Err(Error::InvalidInput(
                "BrownianBridge::build_increments slice length mismatch".into(),
            ));
        }
        // First build levels `W(t_k)` inside `out_increments`
        for (draw_idx, step) in self.steps.iter().enumerate() {
            let z = normals[draw_idx];
            let mean = match step.left_idx {
                None => step.right_weight * out_increments[step.right_idx],
                Some(l_idx) => {
                    step.left_weight * out_increments[l_idx]
                        + step.right_weight * out_increments[step.right_idx]
                }
            };
            out_increments[step.target_idx] = mean + step.sigma * z;
        }
        // Convert levels `W(t_k)` in-place in reverse into increments `W(t_k) - W(t_{k-1})`
        for k in (1..m).rev() {
            out_increments[k] -= out_increments[k - 1];
        }
        Ok(())
    }
}
