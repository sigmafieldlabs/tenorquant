//! Typed correlation matrices, factor-pair routing, calibration builders, and persistence.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tenorquant_core::{Real, StrongId, VariableId};

use crate::{
    Error, Market, MarketBuilder, MarketContext, MarketObjectBuilder, MarketObjectId,
    MarketObjectKind, Result,
};

/// Standard extension-object identifier for [`CorrelationStore`].
pub const CORRELATION_STORE_ID: &str = "MARKET.CORRELATIONS";

/// Type tag for [`CorrelationId`].
#[derive(Debug)]
pub struct CorrelationIdTag;

/// Stable identifier of a correlation matrix in [`CorrelationStore`].
pub type CorrelationId = StrongId<CorrelationIdTag>;

/// Type tag for [`FactorId`].
#[derive(Debug)]
pub struct FactorIdTag;

/// Stable asset-neutral identifier of a correlated risk factor or observable.
pub type FactorId = StrongId<FactorIdTag>;

const SYMMETRY_TOLERANCE: f64 = 1e-12;
const PSD_EIGENVALUE_TOLERANCE: f64 = -1e-10;

/// An immutable, symmetric, unit-diagonal, positive-semidefinite correlation matrix.
#[derive(Debug, Clone)]
pub struct CorrelationMatrix<T: Real> {
    factors: Vec<FactorId>,
    index: BTreeMap<FactorId, usize>,
    entries: Vec<T>,
    min_eigenvalue: f64,
}

impl<T: Real> CorrelationMatrix<T> {
    /// Creates and validates an `n × n` correlation matrix in row-major factor order.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty or duplicate factor list, dimension mismatch, non-finite
    /// values, non-unit diagonal, asymmetry, entries outside `[-1, 1]`, or a negative eigenvalue
    /// below `-1e-10`.
    pub fn new(factors: Vec<FactorId>, entries: Vec<T>) -> Result<Self> {
        let n = factors.len();
        if n == 0 {
            return Err(Error::InvalidSpecification(
                "correlation matrix requires at least one factor".into(),
            ));
        }
        let mut index = BTreeMap::new();
        for (pos, factor) in factors.iter().enumerate() {
            if index.insert(factor.clone(), pos).is_some() {
                return Err(Error::InvalidSpecification(format!(
                    "duplicate correlation factor {factor}"
                )));
            }
        }
        if entries.len() != n.saturating_mul(n) {
            return Err(Error::InvalidSpecification(format!(
                "correlation matrix for {n} factors requires {} entries, found {}",
                n.saturating_mul(n),
                entries.len()
            )));
        }
        let mut primal = vec![0.0_f64; entries.len()];
        for (idx, value) in entries.iter().enumerate() {
            let v = value.value();
            if !v.is_finite() {
                return Err(Error::InvalidSpecification(
                    "correlation matrix entries must be finite".into(),
                ));
            }
            if let Some(slot) = primal.get_mut(idx) {
                *slot = v;
            }
        }
        for row in 0..n {
            let diag = primal
                .get(row * n + row)
                .copied()
                .ok_or_else(|| Error::InvalidSpecification("missing diagonal entry".into()))?;
            if (diag - 1.0).abs() > SYMMETRY_TOLERANCE {
                return Err(Error::InvalidSpecification(format!(
                    "correlation diagonal at row {row} must equal 1, found {diag}"
                )));
            }
            for col in (row + 1)..n {
                let upper = primal
                    .get(row * n + col)
                    .copied()
                    .ok_or_else(|| Error::InvalidSpecification("missing upper entry".into()))?;
                let lower = primal
                    .get(col * n + row)
                    .copied()
                    .ok_or_else(|| Error::InvalidSpecification("missing lower entry".into()))?;
                if (upper - lower).abs() > SYMMETRY_TOLERANCE {
                    return Err(Error::InvalidSpecification(format!(
                        "correlation matrix is not symmetric at ({row}, {col}): {upper} vs {lower}"
                    )));
                }
                if !(-1.0 - SYMMETRY_TOLERANCE..=1.0 + SYMMETRY_TOLERANCE).contains(&upper) {
                    return Err(Error::InvalidSpecification(format!(
                        "correlation at ({row}, {col}) = {upper} lies outside [-1, 1]"
                    )));
                }
            }
        }
        let min_eigenvalue = min_symmetric_eigenvalue(&primal, n)?;
        if min_eigenvalue < PSD_EIGENVALUE_TOLERANCE {
            return Err(Error::InvalidSpecification(format!(
                "correlation matrix is not positive semidefinite (minimum eigenvalue {min_eigenvalue:.6e})"
            )));
        }
        Ok(Self {
            factors,
            index,
            entries,
            min_eigenvalue,
        })
    }

    /// Creates an identity correlation matrix for `factors`.
    ///
    /// # Errors
    ///
    /// Propagates empty or duplicate factor errors.
    pub fn identity(factors: Vec<FactorId>) -> Result<Self> {
        let n = factors.len();
        let mut entries = vec![T::from_f64(0.0); n.saturating_mul(n)];
        for i in 0..n {
            if let Some(slot) = entries.get_mut(i * n + i) {
                *slot = T::from_f64(1.0);
            }
        }
        Self::new(factors, entries)
    }

    /// Builds a symmetric correlation matrix from its strict upper-triangular entries
    /// `(0,1), (0,2), ..., (n-2, n-1)`.
    ///
    /// # Errors
    ///
    /// Returns an error if `upper_triangle` does not have length `n * (n - 1) / 2` or if the
    /// resulting matrix violates correlation bounds or positive semidefiniteness.
    pub fn from_upper_triangle(factors: Vec<FactorId>, upper_triangle: &[T]) -> Result<Self> {
        let n = factors.len();
        let expected = n.saturating_mul(n.saturating_sub(1)) / 2;
        if upper_triangle.len() != expected {
            return Err(Error::InvalidSpecification(format!(
                "upper triangle for {n} factors requires {expected} entries, found {}",
                upper_triangle.len()
            )));
        }
        let mut entries = vec![T::from_f64(0.0); n.saturating_mul(n)];
        let mut cursor = 0_usize;
        for row in 0..n {
            if let Some(diag) = entries.get_mut(row * n + row) {
                *diag = T::from_f64(1.0);
            }
            for col in (row + 1)..n {
                let value = upper_triangle
                    .get(cursor)
                    .cloned()
                    .ok_or_else(|| Error::InvalidSpecification("missing upper entry".into()))?;
                cursor += 1;
                if let Some(u) = entries.get_mut(row * n + col) {
                    *u = value.clone();
                }
                if let Some(l) = entries.get_mut(col * n + row) {
                    *l = value;
                }
            }
        }
        Self::new(factors, entries)
    }

    /// Number of correlated factors.
    pub fn dimension(&self) -> usize {
        self.factors.len()
    }

    /// Ordered factor identifiers.
    pub fn factors(&self) -> &[FactorId] {
        &self.factors
    }

    /// Minimum eigenvalue of the primal symmetric matrix.
    pub fn min_eigenvalue(&self) -> f64 {
        self.min_eigenvalue
    }

    /// Row-major entries slice (`dimension × dimension`).
    pub fn entries(&self) -> &[T] {
        &self.entries
    }

    ///Strict upper-triangular off-diagonal entries in row-major order.
    pub fn upper_triangle(&self) -> Vec<T> {
        let n = self.factors.len();
        let mut out = Vec::with_capacity(n.saturating_mul(n.saturating_sub(1)) / 2);
        for row in 0..n {
            for col in (row + 1)..n {
                if let Some(value) = self.entries.get(row * n + col) {
                    out.push(value.clone());
                }
            }
        }
        out
    }

    /// Resolves the row/column index of `factor`.
    ///
    /// # Errors
    ///
    /// Returns an error if `factor` is absent.
    pub fn index_of(&self, factor: &FactorId) -> Result<usize> {
        self.index
            .get(factor)
            .copied()
            .ok_or_else(|| Error::MissingData(format!("correlation factor {factor}")))
    }

    /// Returns entry `(row, col)`.
    ///
    /// # Errors
    ///
    /// Returns an error when `row` or `col` is out of bounds.
    pub fn entry(&self, row: usize, col: usize) -> Result<&T> {
        let n = self.factors.len();
        if row >= n || col >= n {
            return Err(Error::InvalidSpecification(format!(
                "correlation index ({row}, {col}) out of bounds for dimension {n}"
            )));
        }
        self.entries
            .get(row * n + col)
            .ok_or_else(|| Error::InvalidSpecification("missing correlation entry".into()))
    }

    /// Returns correlation between `left` and `right`.
    ///
    /// # Errors
    ///
    /// Returns an error when either factor is absent.
    pub fn get(&self, left: &FactorId, right: &FactorId) -> Result<T> {
        let row = self.index_of(left)?;
        let col = self.index_of(right)?;
        self.entry(row, col).cloned()
    }

    /// Extracts a validated submatrix in `subset` order.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty or duplicate `subset` or unknown factor IDs.
    pub fn submatrix(&self, subset: &[FactorId]) -> Result<Self> {
        let m = subset.len();
        let indices: Vec<usize> = subset
            .iter()
            .map(|factor| self.index_of(factor))
            .collect::<Result<_>>()?;
        let mut entries = Vec::with_capacity(m.saturating_mul(m));
        for &r in &indices {
            for &c in &indices {
                entries.push(self.entry(r, c)?.clone());
            }
        }
        Self::new(subset.to_vec(), entries)
    }

    /// Evaluates the quadratic form `v^T C v` for a sensitivity/volatility vector `v`.
    ///
    /// # Errors
    ///
    /// Returns an error if `vector.len() != self.dimension()`.
    pub fn quadratic_form(&self, vector: &[T]) -> Result<T> {
        let n = self.factors.len();
        if vector.len() != n {
            return Err(Error::InvalidSpecification(format!(
                "quadratic-form vector length {} does not match correlation dimension {n}",
                vector.len()
            )));
        }
        let mut sum = T::from_f64(0.0);
        for (i, vi) in vector.iter().enumerate() {
            for (j, vj) in vector.iter().enumerate() {
                sum = sum + vi.clone() * self.entry(i, j)?.clone() * vj.clone();
            }
        }
        Ok(sum)
    }

    /// Computes the AD-preserving lower-triangular Cholesky factor `L` (`L L^T = C`) for a
    /// strictly positive-definite correlation matrix.
    ///
    /// # Errors
    ///
    /// Returns an error if the matrix is singular or nearly singular (`pivot <= 1e-12`).
    pub fn cholesky_lower(&self) -> Result<Vec<T>> {
        let n = self.factors.len();
        let mut lower = vec![T::from_f64(0.0); n * n];
        for i in 0..n {
            for j in 0..=i {
                let mut sum = self.entry(i, j)?.clone();
                for k in 0..j {
                    let lik = lower
                        .get(i * n + k)
                        .cloned()
                        .ok_or_else(|| Error::InvalidSpecification("missing L(i,k)".into()))?;
                    let ljk = lower
                        .get(j * n + k)
                        .cloned()
                        .ok_or_else(|| Error::InvalidSpecification("missing L(j,k)".into()))?;
                    sum = sum - lik * ljk;
                }
                if i == j {
                    if sum.value() <= 1e-12 {
                        return Err(Error::InvalidSpecification(format!(
                            "Cholesky factorisation requires strict positive definiteness; pivot {i} = {:.6e}",
                            sum.value()
                        )));
                    }
                    let diag = sum.sqrt()?;
                    if let Some(slot) = lower.get_mut(i * n + i) {
                        *slot = diag;
                    }
                } else {
                    let ljj = lower
                        .get(j * n + j)
                        .cloned()
                        .ok_or_else(|| Error::InvalidSpecification("missing L(j,j)".into()))?;
                    let value = sum / ljj;
                    if let Some(slot) = lower.get_mut(i * n + j) {
                        *slot = value;
                    }
                }
            }
        }
        Ok(lower)
    }
}

fn canonical_pair(left: &FactorId, right: &FactorId) -> (FactorId, FactorId) {
    if left <= right {
        (left.clone(), right.clone())
    } else {
        (right.clone(), left.clone())
    }
}

/// Typed market storage and factor-pair routing for correlation matrices.
#[derive(Debug, Clone)]
pub struct CorrelationStore<T: Real> {
    matrices: BTreeMap<CorrelationId, Arc<CorrelationMatrix<T>>>,
    pair_routes: BTreeMap<(FactorId, FactorId), CorrelationId>,
}

impl<T: Real> Default for CorrelationStore<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Real> CorrelationStore<T> {
    /// Creates an empty correlation store.
    pub fn new() -> Self {
        Self {
            matrices: BTreeMap::new(),
            pair_routes: BTreeMap::new(),
        }
    }

    /// Inserts or replaces a named correlation matrix.
    pub fn insert(&mut self, id: CorrelationId, matrix: Arc<CorrelationMatrix<T>>) {
        self.matrices.insert(id, matrix);
    }

    /// Inserts a named correlation matrix and routes all distinct factor pairs in it to `id`.
    ///
    /// # Errors
    ///
    /// Returns an error if a factor pair is already routed to a different matrix with a
    /// conflicting primal correlation value (`> 1e-12`).
    pub fn insert_routed(
        &mut self,
        id: CorrelationId,
        matrix: Arc<CorrelationMatrix<T>>,
    ) -> Result<()> {
        let factors = matrix.factors();
        for i in 0..factors.len() {
            for j in (i + 1)..factors.len() {
                let (Some(left), Some(right)) = (factors.get(i), factors.get(j)) else {
                    continue;
                };
                let key = canonical_pair(left, right);
                if let Some(existing_id) = self.pair_routes.get(&key)
                    && existing_id != &id
                    && let Some(existing_matrix) = self.matrices.get(existing_id)
                {
                    let existing_val = existing_matrix.get(left, right)?.value();
                    let new_val = matrix.get(left, right)?.value();
                    if (existing_val - new_val).abs() > SYMMETRY_TOLERANCE {
                        return Err(Error::InvalidSpecification(format!(
                            "conflicting correlation route for ({left}, {right}) between {existing_id} ({existing_val}) and {id} ({new_val})"
                        )));
                    }
                }
            }
        }
        for i in 0..factors.len() {
            for j in (i + 1)..factors.len() {
                if let (Some(left), Some(right)) = (factors.get(i), factors.get(j)) {
                    self.pair_routes
                        .insert(canonical_pair(left, right), id.clone());
                }
            }
        }
        self.matrices.insert(id, matrix);
        Ok(())
    }

    /// Explicitly routes one factor pair `(left, right)` to `id`.
    ///
    /// # Errors
    ///
    /// Returns an error if `id` is absent or does not contain both factors.
    pub fn route_pair(
        &mut self,
        left: &FactorId,
        right: &FactorId,
        id: CorrelationId,
    ) -> Result<()> {
        let matrix = self.matrix(&id)?;
        let _ = matrix.get(left, right)?;
        if left != right {
            self.pair_routes.insert(canonical_pair(left, right), id);
        }
        Ok(())
    }

    /// Looks up a correlation matrix by ID.
    ///
    /// # Errors
    ///
    /// Returns an error if `id` is absent.
    pub fn matrix(&self, id: &CorrelationId) -> Result<Arc<CorrelationMatrix<T>>> {
        self.matrices
            .get(id)
            .cloned()
            .ok_or_else(|| Error::MissingData(format!("correlation matrix {id}")))
    }

    /// Resolves the correlation between `left` and `right` via registered pair routes.
    ///
    /// Identical factors return `1` provided the factor appears in at least one registered matrix.
    ///
    /// # Errors
    ///
    /// Returns an error if no route is registered for `(left, right)`.
    pub fn correlation(&self, left: &FactorId, right: &FactorId) -> Result<T> {
        if left == right {
            let known = self
                .matrices
                .values()
                .any(|matrix| matrix.index_of(left).is_ok());
            if known {
                return Ok(T::from_f64(1.0));
            }
            return Err(Error::MissingData(format!(
                "correlation factor {left} is not registered"
            )));
        }
        let key = canonical_pair(left, right);
        let id = self.pair_routes.get(&key).ok_or_else(|| {
            Error::MissingData(format!("correlation route for ({left}, {right})"))
        })?;
        self.matrix(id)?.get(left, right)
    }

    /// Iterates over stored matrices in deterministic ID order.
    pub fn matrices(&self) -> impl Iterator<Item = (&CorrelationId, &Arc<CorrelationMatrix<T>>)> {
        self.matrices.iter()
    }
}

/// Extension kind for [`CorrelationStore`].
#[derive(Debug)]
pub struct CorrelationStoreKind;

impl MarketObjectKind for CorrelationStoreKind {
    type Object<T: Real> = CorrelationStore<T>;
}

/// Looks up a named correlation matrix in `market`.
///
/// # Errors
///
/// Returns an error when [`CORRELATION_STORE_ID`] or `id` is absent.
pub fn correlation_matrix<T: Real>(
    market: &Market<T>,
    id: &CorrelationId,
) -> Result<Arc<CorrelationMatrix<T>>> {
    let store = market.get::<CorrelationStoreKind>(&MarketObjectId::new(CORRELATION_STORE_ID)?)?;
    store.matrix(id)
}

/// Looks up routed correlation between `left` and `right` in `market`.
///
/// # Errors
///
/// Returns an error when [`CORRELATION_STORE_ID`] or the pair route is absent.
pub fn factor_correlation<T: Real>(
    market: &Market<T>,
    left: &FactorId,
    right: &FactorId,
) -> Result<T> {
    let store = market.get::<CorrelationStoreKind>(&MarketObjectId::new(CORRELATION_STORE_ID)?)?;
    store.correlation(left, right)
}

/// Calibratable or truth-constructible [`MarketObjectBuilder`] for a [`CorrelationMatrix`].
///
/// Its `n * (n - 1) / 2` parameters correspond to the strict upper triangle in row-major order.
#[derive(Debug, Clone)]
pub struct CorrelationMatrixBuilder {
    id: CorrelationId,
    factors: Vec<FactorId>,
    variables: Vec<VariableId>,
    initial_values: Vec<f64>,
    route_pairs: bool,
}

impl CorrelationMatrixBuilder {
    /// Creates a correlation matrix builder for `factors` with zero initial off-diagonals.
    ///
    /// # Errors
    ///
    /// Returns an error if `factors` has fewer than two elements or contains duplicates.
    pub fn new(id: CorrelationId, factors: Vec<FactorId>, route_pairs: bool) -> Result<Self> {
        if factors.len() < 2 {
            return Err(Error::InvalidSpecification(
                "CorrelationMatrixBuilder requires at least two factors".into(),
            ));
        }
        let mut seen = BTreeSet::new();
        for factor in &factors {
            if !seen.insert(factor.clone()) {
                return Err(Error::InvalidSpecification(format!(
                    "duplicate factor {factor} in CorrelationMatrixBuilder"
                )));
            }
        }
        let mut variables = Vec::new();
        for row in 0..factors.len() {
            for col in (row + 1)..factors.len() {
                let (Some(left), Some(right)) = (factors.get(row), factors.get(col)) else {
                    continue;
                };
                variables.push(VariableId::new(format!("corr:{id}:{left}:{right}"))?);
            }
        }
        let initial_values = vec![0.0; variables.len()];
        Ok(Self {
            id,
            factors,
            variables,
            initial_values,
            route_pairs,
        })
    }

    /// Matrix identifier built by this builder.
    pub fn id(&self) -> &CorrelationId {
        &self.id
    }
}

impl<T: Real> MarketObjectBuilder<T> for CorrelationMatrixBuilder {
    fn variables(&self) -> &[VariableId] {
        &self.variables
    }

    fn initial_values(&self) -> &[f64] {
        &self.initial_values
    }

    fn build(
        &self,
        parameters: &[T],
        market: &mut MarketBuilder<T>,
        _context: &MarketContext,
    ) -> Result<()> {
        let matrix = Arc::new(CorrelationMatrix::from_upper_triangle(
            self.factors.clone(),
            parameters,
        )?);
        let store_id = MarketObjectId::<CorrelationStoreKind>::new(CORRELATION_STORE_ID)?;
        let mut route_error: Option<Error> = None;
        market.update_object(store_id, CorrelationStore::new, |store| {
            if self.route_pairs {
                if let Err(err) = store.insert_routed(self.id.clone(), Arc::clone(&matrix)) {
                    route_error = Some(err);
                }
            } else {
                store.insert(self.id.clone(), Arc::clone(&matrix));
            }
        });
        if let Some(err) = route_error {
            return Err(err);
        }
        Ok(())
    }
}

/// Versioned persistence specification for a [`CorrelationMatrix`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CorrelationSpec {
    /// Format version, currently `1`.
    pub schema_version: u32,
    /// Matrix identifier.
    pub id: CorrelationId,
    /// Ordered factor identifiers (`n >= 1`).
    pub factors: Vec<FactorId>,
    /// Strict upper-triangular correlation entries (`n * (n - 1) / 2` values in `[-1, 1]`).
    pub upper_triangle: Vec<f64>,
    /// Whether loading into a [`CorrelationStore`] registers all factor-pair routes.
    #[serde(default)]
    pub route_pairs: bool,
}

impl CorrelationSpec {
    /// Captures a primal [`CorrelationMatrix`] as a versioned specification.
    pub fn from_matrix(
        id: CorrelationId,
        matrix: &CorrelationMatrix<f64>,
        route_pairs: bool,
    ) -> Self {
        Self {
            schema_version: 1,
            id,
            factors: matrix.factors().to_vec(),
            upper_triangle: matrix.upper_triangle(),
            route_pairs,
        }
    }

    /// Parses and validates a versioned correlation specification from JSON text.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed JSON, an unsupported `schema_version`, or an invalid
    /// correlation matrix.
    pub fn from_json(text: &str) -> Result<Self> {
        let spec: Self = serde_json::from_str(text)
            .map_err(|err| Error::InvalidSpecification(err.to_string()))?;
        if spec.schema_version != 1 {
            return Err(Error::InvalidSpecification(format!(
                "unsupported correlation schema version {}",
                spec.schema_version
            )));
        }
        let _ = spec.to_matrix()?;
        Ok(spec)
    }

    /// Encodes the specification as JSON text after validating its matrix invariants.
    ///
    /// # Errors
    ///
    /// Propagates matrix validation or JSON serialization errors.
    pub fn to_json(&self) -> Result<String> {
        if self.schema_version != 1 {
            return Err(Error::InvalidSpecification(format!(
                "unsupported correlation schema version {}",
                self.schema_version
            )));
        }
        let _ = self.to_matrix()?;
        serde_json::to_string(self).map_err(|err| Error::InvalidSpecification(err.to_string()))
    }

    /// Builds the validated [`CorrelationMatrix`] described by this specification.
    ///
    /// # Errors
    ///
    /// Propagates correlation validation errors.
    pub fn to_matrix(&self) -> Result<CorrelationMatrix<f64>> {
        CorrelationMatrix::from_upper_triangle(self.factors.clone(), &self.upper_triangle)
    }

    /// Inserts the validated matrix into `store`, honouring `self.route_pairs`.
    ///
    /// # Errors
    ///
    /// Propagates matrix validation or conflicting-route errors.
    pub fn register_in(&self, store: &mut CorrelationStore<f64>) -> Result<()> {
        let matrix = Arc::new(self.to_matrix()?);
        if self.route_pairs {
            store.insert_routed(self.id.clone(), matrix)
        } else {
            store.insert(self.id.clone(), matrix);
            Ok(())
        }
    }
}

/// Deterministic cyclic Jacobi eigenvalue routine returning the smallest eigenvalue of a real
/// symmetric `n × n` matrix.
fn min_symmetric_eigenvalue(matrix: &[f64], n: usize) -> Result<f64> {
    if n == 1 {
        return matrix
            .first()
            .copied()
            .ok_or_else(|| Error::InvalidSpecification("empty 1x1 matrix".into()));
    }
    let mut a = matrix.to_vec();
    let max_sweeps = 64_usize;
    for _ in 0..max_sweeps {
        let mut max_off = 0.0_f64;
        for p in 0..n {
            for q in (p + 1)..n {
                if let Some(&val) = a.get(p * n + q) {
                    max_off = max_off.max(val.abs());
                }
            }
        }
        if max_off <= 1e-14 {
            break;
        }
        for p in 0..n {
            for q in (p + 1)..n {
                let apq = a.get(p * n + q).copied().unwrap_or(0.0);
                if apq.abs() <= 1e-15 {
                    continue;
                }
                let app = a.get(p * n + p).copied().unwrap_or(1.0);
                let aqq = a.get(q * n + q).copied().unwrap_or(1.0);
                let tau = (aqq - app) / (2.0 * apq);
                let t = if tau >= 0.0 {
                    1.0 / (tau + (1.0 + tau * tau).sqrt())
                } else {
                    -1.0 / (-tau + (1.0 + tau * tau).sqrt())
                };
                let c = 1.0 / (1.0 + t * t).sqrt();
                let s = t * c;
                if let Some(slot) = a.get_mut(p * n + p) {
                    *slot = app - t * apq;
                }
                if let Some(slot) = a.get_mut(q * n + q) {
                    *slot = aqq + t * apq;
                }
                if let Some(slot) = a.get_mut(p * n + q) {
                    *slot = 0.0;
                }
                if let Some(slot) = a.get_mut(q * n + p) {
                    *slot = 0.0;
                }
                for r in 0..n {
                    if r == p || r == q {
                        continue;
                    }
                    let arp = a.get(r * n + p).copied().unwrap_or(0.0);
                    let arq = a.get(r * n + q).copied().unwrap_or(0.0);
                    let new_rp = c * arp - s * arq;
                    let new_rq = s * arp + c * arq;
                    if let Some(slot) = a.get_mut(r * n + p) {
                        *slot = new_rp;
                    }
                    if let Some(slot) = a.get_mut(p * n + r) {
                        *slot = new_rp;
                    }
                    if let Some(slot) = a.get_mut(r * n + q) {
                        *slot = new_rq;
                    }
                    if let Some(slot) = a.get_mut(q * n + r) {
                        *slot = new_rq;
                    }
                }
            }
        }
    }
    let mut min_eig = f64::INFINITY;
    for i in 0..n {
        if let Some(&diag) = a.get(i * n + i) {
            min_eig = min_eig.min(diag);
        }
    }
    Ok(min_eig)
}
