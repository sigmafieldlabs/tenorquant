//! Numerical quadrature: Gauss–Legendre, Gauss–Hermite (probabilist normal expectation), and
//! error-controlled adaptive Simpson integration (`CO03`).

use crate::{Error, Real, Result};

/// Computes `n`-point Gauss–Legendre nodes `x_i in (-1, 1)` and weights `w_i > 0` (`sum w_i = 2`)
/// via Newton–Raphson iteration on Legendre polynomials $P_n(x)$.
///
/// # Errors
///
/// Returns [`Error::InvalidInput`] if `n == 0` or `n > 512`.
pub fn gauss_legendre_nodes_weights(n: usize) -> Result<(Vec<f64>, Vec<f64>)> {
    if n == 0 || n > 512 {
        return Err(Error::InvalidInput(format!(
            "Gauss-Legendre order n must lie in 1..=512, found {n}"
        )));
    }
    let mut nodes = vec![0.0; n];
    let mut weights = vec![0.0; n];
    let m = n.div_ceil(2);
    let nf = n as f64;

    for i in 0..m {
        let mut z = libm::cos(std::f64::consts::PI * ((i as f64) + 0.75) / (nf + 0.5));
        let mut pp = 0.0_f64;
        for _ in 0..100 {
            let mut p1 = 1.0_f64;
            let mut p2 = 0.0_f64;
            for j in 1..=n {
                let p3 = p2;
                p2 = p1;
                let jf = j as f64;
                p1 = ((2.0 * jf - 1.0) * z * p2 - (jf - 1.0) * p3) / jf;
            }
            pp = nf * (z * p1 - p2) / (z * z - 1.0);
            let z_prev = z;
            z = z_prev - p1 / pp;
            if (z - z_prev).abs() <= 1e-15 {
                break;
            }
        }
        let w = 2.0 / ((1.0 - z * z) * pp * pp);
        nodes[i] = -z;
        nodes[n - 1 - i] = z;
        weights[i] = w;
        weights[n - 1 - i] = w;
    }
    if n % 2 == 1 {
        nodes[n / 2] = 0.0;
    }
    Ok((nodes, weights))
}

/// Integrates a scalar-generic function `f: f64 -> Result<T>` over `[a, b]` using `n`-point
/// Gauss–Legendre quadrature, preserving exact AD derivatives (`Dual`, `Dual2`, `Adjoint`).
///
/// # Errors
///
/// Returns an error if `a` or `b` is non-finite, `n` is invalid, or `f` returns an error.
pub fn integrate_gauss_legendre<T, F>(a: f64, b: f64, n: usize, mut f: F) -> Result<T>
where
    T: Real,
    F: FnMut(f64) -> Result<T>,
{
    if !a.is_finite() || !b.is_finite() {
        return Err(Error::InvalidInput(
            "integrate_gauss_legendre requires finite endpoints [a, b]".into(),
        ));
    }
    if (b - a).abs() == 0.0 {
        return Ok(T::from_f64(0.0));
    }
    let (nodes, weights) = gauss_legendre_nodes_weights(n)?;
    let half = 0.5 * (b - a);
    let mid = 0.5 * (a + b);
    let mut sum = T::from_f64(0.0);
    for (&xi, &wi) in nodes.iter().zip(&weights) {
        let x = mid + half * xi;
        sum = sum + f(x)? * T::from_f64(wi);
    }
    Ok(sum * T::from_f64(half))
}

/// Computes `n`-point physicist Gauss–Hermite nodes $x_i$ and weights $w_i$ satisfying
/// $\int_{-\infty}^{\infty} e^{-x^2} g(x)\,dx \approx \sum_{i=1}^n w_i g(x_i)$ via Golub–Welsch /
/// orthonormal Hermite Newton iteration.
///
/// # Errors
///
/// Returns [`Error::InvalidInput`] if `n == 0` or `n > 128`.
pub fn gauss_hermite_nodes_weights(n: usize) -> Result<(Vec<f64>, Vec<f64>)> {
    if n == 0 || n > 128 {
        return Err(Error::InvalidInput(format!(
            "Gauss-Hermite order n must lie in 1..=128, found {n}"
        )));
    }
    let pim4 = std::f64::consts::PI.powf(-0.25);
    let mut nodes = vec![0.0; n];
    let mut weights = vec![0.0; n];
    let m = n.div_ceil(2);
    let mut z = 0.0_f64;

    for i in 0..m {
        z = match i {
            0 => {
                (2.0 * (n as f64) + 1.0).sqrt()
                    - 1.855_75 * (2.0 * (n as f64) + 1.0).powf(-1.0 / 6.0)
            }
            1 => z - 1.14 * (n as f64).powf(0.426) / z,
            2 => 1.86 * z - 0.86 * nodes[n - 1],
            3 => 1.91 * z - 0.91 * nodes[n - 2],
            _ => 2.0 * z - nodes[n + 1 - i],
        };
        let mut pp = 0.0_f64;
        for _ in 0..150 {
            let mut p1 = pim4;
            let mut p2 = 0.0_f64;
            for j in 1..=n {
                let p3 = p2;
                p2 = p1;
                let jf = j as f64;
                p1 = z * (2.0 / jf).sqrt() * p2 - ((jf - 1.0) / jf).sqrt() * p3;
            }
            pp = (2.0 * (n as f64)).sqrt() * p2;
            let z_prev = z;
            z = z_prev - p1 / pp;
            if (z - z_prev).abs() <= 1e-14 {
                break;
            }
        }
        let w = 2.0 / (pp * pp);
        nodes[n - 1 - i] = z;
        nodes[i] = -z;
        weights[n - 1 - i] = w;
        weights[i] = w;
    }
    if n % 2 == 1 {
        nodes[n / 2] = 0.0;
    }
    Ok((nodes, weights))
}

/// Evaluates $\mathbb{E}[g(Z)]$ for $Z \sim \mathcal{N}(0, 1)$ using `n`-point probabilist
/// Gauss–Hermite quadrature ($Z_i = \sqrt{2} x_i$, $\tilde{w}_i = w_i / \sqrt{\pi}$), preserving
/// exact AD derivatives in `T: Real`.
///
/// # Errors
///
/// Propagates order or integrand errors.
pub fn integrate_standard_normal<T, F>(n: usize, mut g: F) -> Result<T>
where
    T: Real,
    F: FnMut(f64) -> Result<T>,
{
    let (nodes, weights) = gauss_hermite_nodes_weights(n)?;
    let inv_sqrt_pi = 1.0 / std::f64::consts::PI.sqrt();
    let sqrt2 = std::f64::consts::SQRT_2;
    let mut sum = T::from_f64(0.0);
    for (&x, &w) in nodes.iter().zip(&weights) {
        let z = sqrt2 * x;
        let prob_w = w * inv_sqrt_pi;
        sum = sum + g(z)? * T::from_f64(prob_w);
    }
    Ok(sum)
}

/// Integrates `f` over `[a, b]` using recursive adaptive Simpson quadrature with Lyness (1969)
/// $15\epsilon$ Richardson extrapolation and explicit `max_depth` guard.
///
/// # Errors
///
/// Returns [`Error::InvalidInput`] on invalid bounds/tolerance or [`Error::NotConverged`] if
/// `max_depth` is exhausted before achieving `tolerance`.
pub fn adaptive_simpson<F>(
    a: f64,
    b: f64,
    tolerance: f64,
    max_depth: usize,
    mut f: F,
) -> Result<f64>
where
    F: FnMut(f64) -> Result<f64>,
{
    if !a.is_finite() || !b.is_finite() || !tolerance.is_finite() || tolerance <= 0.0 {
        return Err(Error::InvalidInput(
            "adaptive_simpson requires finite bounds and positive tolerance".into(),
        ));
    }
    if (b - a).abs() == 0.0 {
        return Ok(0.0);
    }
    let fa = f(a)?;
    let fb = f(b)?;
    let m = 0.5 * (a + b);
    let fm = f(m)?;
    let whole = (b - a) / 6.0 * (fa + 4.0 * fm + fb);
    simpson_recurse(&mut f, (a, b, tolerance), (fa, fm, fb, whole), max_depth)
}

fn simpson_recurse<F>(
    f: &mut F,
    bounds_tol: (f64, f64, f64),
    evals: (f64, f64, f64, f64),
    depth_remaining: usize,
) -> Result<f64>
where
    F: FnMut(f64) -> Result<f64>,
{
    let (a, b, tol) = bounds_tol;
    let (fa, fm, fb, whole) = evals;
    let m = 0.5 * (a + b);
    let lm = 0.5 * (a + m);
    let rm = 0.5 * (m + b);
    let flm = f(lm)?;
    let frm = f(rm)?;
    let left = (m - a) / 6.0 * (fa + 4.0 * flm + fm);
    let right = (b - m) / 6.0 * (fm + 4.0 * frm + fb);
    let delta = left + right - whole;
    if delta.abs() <= 15.0 * tol {
        return Ok(left + right + delta / 15.0);
    }
    if depth_remaining == 0 {
        return Err(Error::NotConverged(
            "adaptive_simpson exceeded maximum recursion depth before reaching tolerance".into(),
        ));
    }
    let l_val = simpson_recurse(
        f,
        (a, m, 0.5 * tol),
        (fa, flm, fm, left),
        depth_remaining - 1,
    )?;
    let r_val = simpson_recurse(
        f,
        (m, b, 0.5 * tol),
        (fm, frm, fb, right),
        depth_remaining - 1,
    )?;
    Ok(l_val + r_val)
}
