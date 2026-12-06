//! Production reverse-mode (adjoint) and dense forward-mode automatic differentiation (`D1/CO03`).
//!
//! Provides:
//! - [`VariableSpace`]: deterministic bidirectional mapping between semantic [`VariableId`]s and
//!   compact `0..N` indices.
//! - [`Adjoint`]: `Copy` reverse-mode [`Real`] scalar recorded onto a reusable [`AdjointTape`]
//!   arena with zero per-operation heap allocation and `O(1)` pathwise [`TapeCheckpoint`]
//!   rewinding for Monte Carlo simulations.
//! - [`DenseDual`]: contiguous `Vec<f64>` forward-mode gradient over a shared [`VariableSpace`]
//!   for fixed-dimension Jacobian and HVP workloads.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::ops::{Add, Div, Mul, Neg, Sub};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use crate::{Error, Matrix, Real, Result, VariableId};

const CONST_INDEX: u32 = u32::MAX;

static NEXT_TAPE_ID: AtomicU64 = AtomicU64::new(1);

/// Deterministic bidirectional mapping between semantic [`VariableId`]s and contiguous `0..N` slots.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VariableSpace {
    ids: Vec<VariableId>,
    by_id: BTreeMap<VariableId, u32>,
}

impl VariableSpace {
    /// Creates an empty variable space.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a variable space from an ordered slice of unique [`VariableId`]s.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if `ids` contains duplicate identifiers or exceeds `u32::MAX - 1`.
    pub fn from_ids(ids: &[VariableId]) -> Result<Self> {
        let mut space = Self::with_capacity(ids.len());
        for id in ids {
            if space.by_id.contains_key(id) {
                return Err(Error::InvalidInput(format!(
                    "duplicate variable identifier {id} in VariableSpace"
                )));
            }
            let _ = space.intern(id.clone())?;
        }
        Ok(space)
    }

    /// Creates an empty variable space with pre-allocated capacity.
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            ids: Vec::with_capacity(capacity),
            by_id: BTreeMap::new(),
        }
    }

    /// Interns `id`, returning its existing `u32` slot or assigning the next sequential slot.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if the variable count reaches `u32::MAX`.
    pub fn intern(&mut self, id: VariableId) -> Result<u32> {
        if let Some(&existing) = self.by_id.get(&id) {
            return Ok(existing);
        }
        let idx = u32::try_from(self.ids.len()).map_err(|_| {
            Error::InvalidInput("VariableSpace exceeded maximum u32 variable count".into())
        })?;
        if idx == CONST_INDEX {
            return Err(Error::InvalidInput(
                "VariableSpace exceeded maximum addressable variable index".into(),
            ));
        }
        self.by_id.insert(id.clone(), idx);
        self.ids.push(id);
        Ok(idx)
    }

    /// Looks up the dense slot of `id`.
    pub fn index_of(&self, id: &VariableId) -> Option<u32> {
        self.by_id.get(id).copied()
    }

    /// Looks up the [`VariableId`] at `slot`.
    pub fn id_at(&self, slot: u32) -> Option<&VariableId> {
        usize::try_from(slot).ok().and_then(|i| self.ids.get(i))
    }

    /// Ordered slice of registered [`VariableId`]s.
    pub fn ids(&self) -> &[VariableId] {
        &self.ids
    }

    /// Number of registered independent variables.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Whether no variables have been registered.
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Clears all entries while retaining `Vec` capacity.
    pub fn clear(&mut self) {
        self.ids.clear();
        self.by_id.clear();
    }
}

#[derive(Debug, Clone, Copy)]
struct TapeNode {
    left: u32,
    right: u32,
    w_left: f64,
    w_right: f64,
}

#[derive(Debug, Default)]
struct TapeStorage {
    tape_id: u64,
    space: VariableSpace,
    input_node_indices: Vec<u32>,
    nodes: Vec<TapeNode>,
    adjoints: Vec<f64>,
    checkpoint_adjoints: Vec<f64>,
    checkpoint_node_count: Option<usize>,
    mismatch_error: Option<String>,
}

impl TapeStorage {
    fn with_capacity(vars_capacity: usize, nodes_capacity: usize) -> Self {
        Self {
            tape_id: NEXT_TAPE_ID.fetch_add(1, AtomicOrdering::Relaxed),
            space: VariableSpace::with_capacity(vars_capacity),
            input_node_indices: Vec::with_capacity(vars_capacity),
            nodes: Vec::with_capacity(nodes_capacity),
            adjoints: Vec::with_capacity(nodes_capacity),
            checkpoint_adjoints: Vec::new(),
            checkpoint_node_count: None,
            mismatch_error: None,
        }
    }

    fn reset_keep_capacity(&mut self) {
        self.tape_id = NEXT_TAPE_ID.fetch_add(1, AtomicOrdering::Relaxed);
        self.space.clear();
        self.input_node_indices.clear();
        self.nodes.clear();
        self.adjoints.clear();
        self.checkpoint_adjoints.clear();
        self.checkpoint_node_count = None;
        self.mismatch_error = None;
    }

    fn push_node(&mut self, node: TapeNode) -> u32 {
        match u32::try_from(self.nodes.len()) {
            Ok(idx) if idx != CONST_INDEX => {
                self.nodes.push(node);
                idx
            }
            _ => {
                self.mismatch_error =
                    Some("AdjointTape exceeded maximum u32 node capacity".to_owned());
                CONST_INDEX
            }
        }
    }

    fn check_operand(&mut self, operand: Adjoint) -> u32 {
        if operand.index == CONST_INDEX {
            return CONST_INDEX;
        }
        if operand.tape_id != self.tape_id {
            self.mismatch_error = Some(format!(
                "Adjoint variable from tape {} used inside active tape {}",
                operand.tape_id, self.tape_id
            ));
            return CONST_INDEX;
        }
        if usize::try_from(operand.index).map_or(true, |idx| idx >= self.nodes.len()) {
            self.mismatch_error = Some(format!(
                "Adjoint node index {} is out of bounds for tape length {} (possibly rewound past checkpoint)",
                operand.index,
                self.nodes.len()
            ));
            return CONST_INDEX;
        }
        operand.index
    }
}

std::thread_local! {
    static ACTIVE_TAPE: RefCell<Option<TapeStorage>> = const { RefCell::new(None) };
}

fn record_unary(operand: Adjoint, value: f64, deriv: f64) -> Adjoint {
    if operand.index == CONST_INDEX {
        return Adjoint::constant(value);
    }
    ACTIVE_TAPE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(storage) = borrow.as_mut() else {
            return Adjoint {
                value,
                index: CONST_INDEX,
                tape_id: 0,
            };
        };
        let child = storage.check_operand(operand);
        if child == CONST_INDEX {
            return Adjoint::constant(value);
        }
        let idx = storage.push_node(TapeNode {
            left: child,
            right: CONST_INDEX,
            w_left: deriv,
            w_right: 0.0,
        });
        Adjoint {
            value,
            index: idx,
            tape_id: storage.tape_id,
        }
    })
}

fn record_binary(lhs: Adjoint, rhs: Adjoint, value: f64, w_left: f64, w_right: f64) -> Adjoint {
    if lhs.index == CONST_INDEX && rhs.index == CONST_INDEX {
        return Adjoint::constant(value);
    }
    ACTIVE_TAPE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(storage) = borrow.as_mut() else {
            return Adjoint::constant(value);
        };
        let left = storage.check_operand(lhs);
        let right = storage.check_operand(rhs);
        if left == CONST_INDEX && right == CONST_INDEX {
            return Adjoint::constant(value);
        }
        let idx = storage.push_node(TapeNode {
            left,
            right,
            w_left,
            w_right,
        });
        Adjoint {
            value,
            index: idx,
            tape_id: storage.tape_id,
        }
    })
}

/// Reverse-mode automatic-differentiation scalar (`D1/CO03`).
///
/// `Adjoint` is a 24-byte `Copy` handle (`value`, `node_index`, `tape_id`). Arithmetic and
/// elementary functions push compact 24-byte `TapeNode` records onto the active [`AdjointTape`]
/// without heap allocations once the arena is warmed up. Constants (`Adjoint::from_f64`) do not
/// touch thread-local storage or allocate tape nodes.
#[derive(Debug, Clone, Copy)]
pub struct Adjoint {
    value: f64,
    index: u32,
    tape_id: u64,
}

impl Adjoint {
    /// Creates an untracked constant with zero derivatives.
    pub const fn constant(value: f64) -> Self {
        Self {
            value,
            index: CONST_INDEX,
            tape_id: 0,
        }
    }

    /// Registers or reuses an independent variable `id` on the currently active [`AdjointTape`]
    /// recording scope.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if called outside `AdjointTape::record`.
    pub fn variable_on_active_tape(id: VariableId, value: f64) -> Result<Self> {
        ACTIVE_TAPE.with(|cell| {
            let mut borrow = cell.borrow_mut();
            let storage = borrow.as_mut().ok_or_else(|| {
                Error::InvalidInput(
                    "Adjoint::variable_on_active_tape called outside AdjointTape::record".into(),
                )
            })?;
            register_variable_in_storage(storage, id, value)
        })
    }

    /// Returns the primal `f64` value.
    pub const fn value(self) -> f64 {
        self.value
    }

    /// Whether this scalar is a pure untracked constant.
    pub const fn is_constant(self) -> bool {
        self.index == CONST_INDEX
    }

    /// Exponential `exp(self)`.
    pub fn exp(self) -> Self {
        let v = libm::exp(self.value);
        record_unary(self, v, v)
    }

    /// Natural logarithm `ln(self)`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidDomain`] when `self.value <= 0.0`.
    pub fn ln(self) -> Result<Self> {
        if self.value <= 0.0 {
            return Err(Error::InvalidDomain(format!(
                "natural logarithm requires a positive value, found {}",
                self.value
            )));
        }
        Ok(record_unary(self, libm::log(self.value), 1.0 / self.value))
    }

    /// Square root `sqrt(self)`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidDomain`] when `self.value < 0.0`.
    pub fn sqrt(self) -> Result<Self> {
        if self.value < 0.0 {
            return Err(Error::InvalidDomain(format!(
                "square root requires a non-negative value, found {}",
                self.value
            )));
        }
        let v = libm::sqrt(self.value);
        let d = if v == 0.0 { f64::INFINITY } else { 0.5 / v };
        Ok(record_unary(self, v, d))
    }

    /// Constant-exponent power `self^exponent`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidDomain`] when the result is non-real.
    pub fn powf(self, exponent: f64) -> Result<Self> {
        let v = libm::pow(self.value, exponent);
        if v.is_nan() && !self.value.is_nan() && !exponent.is_nan() {
            return Err(Error::InvalidDomain(format!(
                "{} raised to {exponent} is not real",
                self.value
            )));
        }
        let d = exponent * libm::pow(self.value, exponent - 1.0);
        Ok(record_unary(self, v, d))
    }

    /// Absolute value `|self|` with zero subgradient at `0.0`.
    pub fn abs(self) -> Self {
        let d = if self.value > 0.0 {
            1.0
        } else if self.value < 0.0 {
            -1.0
        } else {
            0.0
        };
        record_unary(self, libm::fabs(self.value), d)
    }

    /// Error function `erf(self)`.
    pub fn erf(self) -> Self {
        let d = 2.0 / std::f64::consts::PI.sqrt() * libm::exp(-self.value * self.value);
        record_unary(self, libm::erf(self.value), d)
    }

    /// Standard normal PDF `phi(self)`.
    pub fn normal_pdf(self) -> Self {
        let v = libm::exp(-0.5 * self.value * self.value) / std::f64::consts::TAU.sqrt();
        record_unary(self, v, -self.value * v)
    }

    /// Standard normal CDF `Phi(self)`.
    pub fn normal_cdf(self) -> Self {
        let v = 0.5 * (1.0 + libm::erf(self.value / std::f64::consts::SQRT_2));
        let d = libm::exp(-0.5 * self.value * self.value) / std::f64::consts::TAU.sqrt();
        record_unary(self, v, d)
    }

    /// Sine `sin(self)`.
    pub fn sin(self) -> Self {
        record_unary(self, libm::sin(self.value), libm::cos(self.value))
    }

    /// Cosine `cos(self)`.
    pub fn cos(self) -> Self {
        record_unary(self, libm::cos(self.value), -libm::sin(self.value))
    }

    /// Quadrant-preserving `atan2(self, other)`.
    pub fn atan2(self, other: Self) -> Self {
        let denom = self.value * self.value + other.value * other.value;
        let v = libm::atan2(self.value, other.value);
        if denom == 0.0 {
            return Self::constant(v);
        }
        record_binary(self, other, v, other.value / denom, -self.value / denom)
    }
}

impl PartialEq for Adjoint {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl PartialOrd for Adjoint {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        self.value.partial_cmp(&other.value)
    }
}

impl Add for Adjoint {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        record_binary(self, rhs, self.value + rhs.value, 1.0, 1.0)
    }
}

impl Sub for Adjoint {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self::Output {
        record_binary(self, rhs, self.value - rhs.value, 1.0, -1.0)
    }
}

impl Mul for Adjoint {
    type Output = Self;

    fn mul(self, rhs: Self) -> Self::Output {
        record_binary(self, rhs, self.value * rhs.value, rhs.value, self.value)
    }
}

impl Div for Adjoint {
    type Output = Self;

    fn div(self, rhs: Self) -> Self::Output {
        let inv = 1.0 / rhs.value;
        record_binary(self, rhs, self.value * inv, inv, -self.value * inv * inv)
    }
}

impl Neg for Adjoint {
    type Output = Self;

    fn neg(self) -> Self::Output {
        record_unary(self, -self.value, -1.0)
    }
}

impl crate::sealed::Sealed for Adjoint {}

impl Real for Adjoint {
    fn from_f64(value: f64) -> Self {
        Self::constant(value)
    }

    fn value(&self) -> f64 {
        Self::value(*self)
    }

    fn exp(self) -> Self {
        Self::exp(self)
    }

    fn ln(self) -> Result<Self> {
        Self::ln(self)
    }

    fn sqrt(self) -> Result<Self> {
        Self::sqrt(self)
    }

    fn powf(self, exponent: f64) -> Result<Self> {
        Self::powf(self, exponent)
    }

    fn abs(self) -> Self {
        Self::abs(self)
    }

    fn erf(self) -> Self {
        Self::erf(self)
    }

    fn normal_pdf(self) -> Self {
        Self::normal_pdf(self)
    }

    fn normal_cdf(self) -> Self {
        Self::normal_cdf(self)
    }

    fn sin(self) -> Self {
        Self::sin(self)
    }

    fn cos(self) -> Self {
        Self::cos(self)
    }

    fn atan2(self, other: Self) -> Self {
        Self::atan2(self, other)
    }
}

fn register_variable_in_storage(
    storage: &mut TapeStorage,
    id: VariableId,
    value: f64,
) -> Result<Adjoint> {
    let slot = usize::try_from(storage.space.intern(id)?)
        .map_err(|_| Error::InvalidInput("variable slot overflow".into()))?;
    let node_idx = storage.push_node(TapeNode {
        left: CONST_INDEX,
        right: CONST_INDEX,
        w_left: 0.0,
        w_right: 0.0,
    });
    if node_idx == CONST_INDEX {
        return Err(Error::InvalidInput(
            "AdjointTape node capacity exceeded while registering variable".into(),
        ));
    }
    if slot == storage.input_node_indices.len() {
        storage.input_node_indices.push(node_idx);
    } else if let Some(entry) = storage.input_node_indices.get_mut(slot) {
        *entry = node_idx;
    }
    Ok(Adjoint {
        value,
        index: node_idx,
        tape_id: storage.tape_id,
    })
}

/// Saved position on an [`AdjointTape`] enabling `O(1)` pathwise Monte Carlo rewinding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TapeCheckpoint {
    node_count: usize,
    tape_id: u64,
}

/// Evaluated reverse-mode gradient mapped onto a [`VariableSpace`].
#[derive(Debug, Clone)]
pub struct AdjointGradient {
    space: VariableSpace,
    values: Vec<f64>,
}

impl AdjointGradient {
    /// Underlying [`VariableSpace`].
    pub fn space(&self) -> &VariableSpace {
        &self.space
    }

    /// Dense gradient entries aligned with `self.space().ids()`.
    pub fn values(&self) -> &[f64] {
        &self.values
    }

    /// Partial derivative with respect to `id`, or `0.0` when absent.
    pub fn derivative(&self, id: &VariableId) -> f64 {
        self.space
            .index_of(id)
            .and_then(|slot| usize::try_from(slot).ok())
            .and_then(|idx| self.values.get(idx).copied())
            .unwrap_or(0.0)
    }

    /// Converts non-zero gradient entries into a deterministic `BTreeMap<VariableId, f64>`.
    pub fn to_btree_map(&self) -> BTreeMap<VariableId, f64> {
        let mut map = BTreeMap::new();
        for (id, &val) in self.space.ids().iter().zip(&self.values) {
            if val != 0.0 {
                map.insert(id.clone(), val);
            }
        }
        map
    }
}

/// Active recording handle passed to the closure of [`AdjointTape::record`].
pub struct TapeScope {
    _private: (),
}

impl TapeScope {
    /// Registers an independent variable `id` with primal `value` on the active tape.
    ///
    /// # Errors
    ///
    /// Returns an error if variable or node capacity is exceeded.
    pub fn variable(&self, id: VariableId, value: f64) -> Result<Adjoint> {
        Adjoint::variable_on_active_tape(id, value)
    }

    /// Registers a slice of `(VariableId, f64)` pairs in order.
    ///
    /// # Errors
    ///
    /// Propagates variable-registration errors.
    pub fn variables(&self, vars: &[(VariableId, f64)]) -> Result<Vec<Adjoint>> {
        let mut out = Vec::with_capacity(vars.len());
        for (id, value) in vars {
            out.push(self.variable(id.clone(), *value)?);
        }
        Ok(out)
    }

    /// Number of `TapeNode` entries currently recorded on the active tape.
    pub fn node_count(&self) -> usize {
        ACTIVE_TAPE.with(|cell| {
            cell.borrow()
                .as_ref()
                .map_or(0, |storage| storage.nodes.len())
        })
    }

    /// Captures a [`TapeCheckpoint`] at the current tape position (for example, immediately after
    /// building `Market<Adjoint>`, prior to simulating Monte Carlo paths).
    ///
    /// # Errors
    ///
    /// Returns an error if no active tape exists or a tape error has already occurred.
    pub fn checkpoint(&self) -> Result<TapeCheckpoint> {
        ACTIVE_TAPE.with(|cell| {
            let mut borrow = cell.borrow_mut();
            let storage = borrow.as_mut().ok_or_else(|| {
                Error::InvalidInput("TapeScope::checkpoint called without active tape".into())
            })?;
            if let Some(err) = &storage.mismatch_error {
                return Err(Error::InvalidInput(err.clone()));
            }
            let count = storage.nodes.len();
            storage.checkpoint_adjoints.clear();
            storage.checkpoint_adjoints.resize(count, 0.0);
            storage.checkpoint_node_count = Some(count);
            Ok(TapeCheckpoint {
                node_count: count,
                tape_id: storage.tape_id,
            })
        })
    }

    /// Propagates `seed * d(output)` backward from the end of the tape down to `checkpoint`,
    /// accumulates sensitivities into the checkpoint buffer, and rewinds the tape back to
    /// `checkpoint.node_count` with zero heap deallocation.
    ///
    /// # Errors
    ///
    /// Returns an error if `checkpoint` or `output` does not belong to the active tape.
    pub fn accumulate_and_rewind(
        &self,
        output: Adjoint,
        seed: f64,
        checkpoint: TapeCheckpoint,
    ) -> Result<()> {
        ACTIVE_TAPE.with(|cell| {
            let mut borrow = cell.borrow_mut();
            let storage = borrow.as_mut().ok_or_else(|| {
                Error::InvalidInput("accumulate_and_rewind called without active tape".into())
            })?;
            if let Some(err) = &storage.mismatch_error {
                return Err(Error::InvalidInput(err.clone()));
            }
            if checkpoint.tape_id != storage.tape_id
                || storage.checkpoint_node_count != Some(checkpoint.node_count)
                || checkpoint.node_count > storage.nodes.len()
            {
                return Err(Error::InvalidInput(
                    "invalid or stale TapeCheckpoint passed to accumulate_and_rewind".into(),
                ));
            }
            if output.index == CONST_INDEX || seed == 0.0 {
                storage.nodes.truncate(checkpoint.node_count);
                return Ok(());
            }
            if output.tape_id != storage.tape_id {
                return Err(Error::InvalidInput(
                    "output Adjoint belongs to a different tape".into(),
                ));
            }
            let out_idx = usize::try_from(output.index)
                .map_err(|_| Error::InvalidInput("invalid Adjoint output index".into()))?;
            if out_idx >= storage.nodes.len() {
                return Err(Error::InvalidInput(
                    "Adjoint output index exceeds active tape length".into(),
                ));
            }
            let cp = checkpoint.node_count;
            if out_idx < cp {
                if let Some(slot) = storage.checkpoint_adjoints.get_mut(out_idx) {
                    *slot += seed;
                }
                storage.nodes.truncate(cp);
                return Ok(());
            }

            let tail_len = storage.nodes.len() - cp;
            storage.adjoints.clear();
            storage.adjoints.resize(tail_len, 0.0);
            if let Some(slot) = storage.adjoints.get_mut(out_idx - cp) {
                *slot = seed;
            }
            for abs_idx in (cp..storage.nodes.len()).rev() {
                let adj = storage.adjoints[abs_idx - cp];
                if adj == 0.0 {
                    continue;
                }
                let node = storage.nodes[abs_idx];
                if node.left != CONST_INDEX
                    && let Ok(l_idx) = usize::try_from(node.left)
                {
                    let contrib = adj * node.w_left;
                    if l_idx < cp {
                        storage.checkpoint_adjoints[l_idx] += contrib;
                    } else {
                        storage.adjoints[l_idx - cp] += contrib;
                    }
                }
                if node.right != CONST_INDEX
                    && let Ok(r_idx) = usize::try_from(node.right)
                {
                    let contrib = adj * node.w_right;
                    if r_idx < cp {
                        storage.checkpoint_adjoints[r_idx] += contrib;
                    } else {
                        storage.adjoints[r_idx - cp] += contrib;
                    }
                }
            }
            storage.nodes.truncate(cp);
            Ok(())
        })
    }

    /// Completes the single upstream reverse sweep from `checkpoint` down to node `0` after all
    /// pathwise `accumulate_and_rewind` calls have finished.
    ///
    /// # Errors
    ///
    /// Returns an error if `checkpoint` does not match the active tape.
    pub fn finish_checkpoint_gradient(
        &self,
        checkpoint: TapeCheckpoint,
    ) -> Result<AdjointGradient> {
        ACTIVE_TAPE.with(|cell| {
            let mut borrow = cell.borrow_mut();
            let storage = borrow.as_mut().ok_or_else(|| {
                Error::InvalidInput("finish_checkpoint_gradient called without active tape".into())
            })?;
            if let Some(err) = &storage.mismatch_error {
                return Err(Error::InvalidInput(err.clone()));
            }
            if checkpoint.tape_id != storage.tape_id
                || storage.checkpoint_node_count != Some(checkpoint.node_count)
                || checkpoint.node_count > storage.nodes.len()
            {
                return Err(Error::InvalidInput(
                    "invalid TapeCheckpoint in finish_checkpoint_gradient".into(),
                ));
            }
            let cp = checkpoint.node_count;
            storage.adjoints.clear();
            storage
                .adjoints
                .extend_from_slice(&storage.checkpoint_adjoints[..cp]);
            propagate_reverse(&storage.nodes[..cp], &mut storage.adjoints);
            Ok(extract_gradient(storage))
        })
    }

    /// Computes a full reverse-mode gradient of `output` with respect to all variables registered
    /// in this scope without mutating the recorded nodes (allowing multiple outputs to be
    /// differentiated from the same recorded tape!).
    ///
    /// # Errors
    ///
    /// Returns an error if a tape mismatch occurred or `output` belongs to another tape.
    pub fn gradient(&self, output: Adjoint) -> Result<AdjointGradient> {
        ACTIVE_TAPE.with(|cell| {
            let mut borrow = cell.borrow_mut();
            let storage = borrow
                .as_mut()
                .ok_or_else(|| Error::InvalidInput("gradient called without active tape".into()))?;
            reverse_sweep_storage(storage, output, 1.0)
        })
    }
}

fn propagate_reverse(nodes: &[TapeNode], adjoints: &mut [f64]) {
    for idx in (0..nodes.len()).rev() {
        let adj = adjoints[idx];
        if adj == 0.0 {
            continue;
        }
        let node = nodes[idx];
        if node.left != CONST_INDEX
            && let Ok(l_idx) = usize::try_from(node.left)
            && let Some(slot) = adjoints.get_mut(l_idx)
        {
            *slot += adj * node.w_left;
        }
        if node.right != CONST_INDEX
            && let Ok(r_idx) = usize::try_from(node.right)
            && let Some(slot) = adjoints.get_mut(r_idx)
        {
            *slot += adj * node.w_right;
        }
    }
}

fn extract_gradient(storage: &TapeStorage) -> AdjointGradient {
    let mut values = Vec::with_capacity(storage.input_node_indices.len());
    for &node_idx in &storage.input_node_indices {
        let val = usize::try_from(node_idx)
            .ok()
            .and_then(|i| storage.adjoints.get(i).copied())
            .unwrap_or(0.0);
        values.push(val);
    }
    AdjointGradient {
        space: storage.space.clone(),
        values,
    }
}

fn reverse_sweep_storage(
    storage: &mut TapeStorage,
    output: Adjoint,
    seed: f64,
) -> Result<AdjointGradient> {
    if let Some(err) = &storage.mismatch_error {
        return Err(Error::InvalidInput(err.clone()));
    }
    let len = storage.nodes.len();
    storage.adjoints.clear();
    storage.adjoints.resize(len, 0.0);
    if output.index != CONST_INDEX && seed != 0.0 {
        if output.tape_id != storage.tape_id {
            return Err(Error::InvalidInput(
                "Adjoint output belongs to a different tape".into(),
            ));
        }
        let out_idx = usize::try_from(output.index)
            .map_err(|_| Error::InvalidInput("invalid Adjoint output index".into()))?;
        let slot = storage.adjoints.get_mut(out_idx).ok_or_else(|| {
            Error::InvalidInput("Adjoint output index out of bounds on tape".into())
        })?;
        *slot = seed;
        propagate_reverse(&storage.nodes, &mut storage.adjoints);
    }
    Ok(extract_gradient(storage))
}

struct ScopeGuard<'a> {
    tape: &'a mut AdjointTape,
    previous: Option<TapeStorage>,
}

impl Drop for ScopeGuard<'_> {
    fn drop(&mut self) {
        let prev = self.previous.take();
        let finished = ACTIVE_TAPE.with(|cell| std::mem::replace(&mut *cell.borrow_mut(), prev));
        if let Some(storage) = finished {
            self.tape.storage = storage;
        }
    }
}

/// Reusable arena-backed reverse-mode automatic-differentiation tape (`D1/CO03`).
///
/// Reusing a single `AdjointTape` across repeated evaluations or Monte Carlo batches retains the
/// underlying `Vec<TapeNode>` and adjoint scratchpad allocations, eliminating per-operation heap
/// churn while remaining 100% safe (`#![forbid(unsafe_code)]`) and WebAssembly compatible.
#[derive(Debug, Default)]
pub struct AdjointTape {
    storage: TapeStorage,
}

impl AdjointTape {
    /// Creates an empty tape.
    pub fn new() -> Self {
        Self {
            storage: TapeStorage::with_capacity(64, 1024),
        }
    }

    /// Creates a tape with explicit variable and node arena capacities.
    pub fn with_capacity(vars_capacity: usize, nodes_capacity: usize) -> Self {
        Self {
            storage: TapeStorage::with_capacity(vars_capacity, nodes_capacity),
        }
    }

    /// Number of nodes recorded in the most recent `record` pass.
    pub fn node_count(&self) -> usize {
        self.storage.nodes.len()
    }

    /// Allocated node capacity of the reusable arena.
    pub fn node_capacity(&self) -> usize {
        self.storage.nodes.capacity()
    }

    /// Resets the tape and executes `f` inside an active recording scope.
    ///
    /// Even if `f` returns `Err`, the arena buffers are returned cleanly to `self` via RAII drop.
    ///
    /// # Errors
    ///
    /// Propagates any error returned by `f` or any tape-mismatch error recorded during `f`.
    pub fn record<R, F>(&mut self, f: F) -> Result<R>
    where
        F: FnOnce(&TapeScope) -> Result<R>,
    {
        self.storage.reset_keep_capacity();
        let to_install = std::mem::take(&mut self.storage);
        let previous = ACTIVE_TAPE.with(|cell| cell.borrow_mut().replace(to_install));
        let guard = ScopeGuard {
            tape: self,
            previous,
        };
        let scope = TapeScope { _private: () };
        let result = f(&scope)?;
        let mismatch = ACTIVE_TAPE.with(|cell| {
            cell.borrow()
                .as_ref()
                .and_then(|s| s.mismatch_error.clone())
        });
        drop(guard);
        if let Some(err) = mismatch {
            return Err(Error::InvalidInput(err));
        }
        Ok(result)
    }

    /// Differentiates `output` recorded during the most recent `record` call.
    ///
    /// # Errors
    ///
    /// Returns an error if `output` does not belong to the most recent `record` pass.
    pub fn gradient(&mut self, output: Adjoint) -> Result<AdjointGradient> {
        reverse_sweep_storage(&mut self.storage, output, 1.0)
    }

    /// Records `f` over `inputs` and returns `(primal_value, AdjointGradient)` in a single call.
    ///
    /// # Errors
    ///
    /// Propagates domain, evaluation, or tape errors.
    pub fn value_and_gradient<F>(
        &mut self,
        inputs: &[(VariableId, f64)],
        f: F,
    ) -> Result<(f64, AdjointGradient)>
    where
        F: FnOnce(&[Adjoint]) -> Result<Adjoint>,
    {
        let out = self.record(|scope| {
            let vars = scope.variables(inputs)?;
            f(&vars)
        })?;
        let grad = self.gradient(out)?;
        Ok((out.value(), grad))
    }

    /// Evaluates the Hessian-vector product `H(x) * direction` via central directional difference
    /// of exact reverse-mode gradients (`2` reverse sweeps regardless of parameter dimension `N`).
    ///
    /// # Errors
    ///
    /// Returns an error on dimension mismatch, non-positive `step`, or evaluation failure.
    pub fn hessian_vector_product<F>(
        &mut self,
        inputs: &[(VariableId, f64)],
        direction: &[f64],
        step: f64,
        mut f: F,
    ) -> Result<Vec<f64>>
    where
        F: FnMut(&[Adjoint]) -> Result<Adjoint>,
    {
        if inputs.is_empty() || inputs.len() != direction.len() || !step.is_finite() || step <= 0.0
        {
            return Err(Error::InvalidInput(
                "hessian_vector_product requires matching non-empty inputs/direction and positive step"
                    .into(),
            ));
        }
        let up: Vec<(VariableId, f64)> = inputs
            .iter()
            .zip(direction)
            .map(|((id, x), &v)| (id.clone(), x + step * v))
            .collect();
        let dn: Vec<(VariableId, f64)> = inputs
            .iter()
            .zip(direction)
            .map(|((id, x), &v)| (id.clone(), x - step * v))
            .collect();
        let (_, g_up) = self.value_and_gradient(&up, &mut f)?;
        let (_, g_dn) = self.value_and_gradient(&dn, &mut f)?;
        let inv_two_h = 0.5 / step;
        Ok(g_up
            .values()
            .iter()
            .zip(g_dn.values())
            .map(|(u, d)| (u - d) * inv_two_h)
            .collect())
    }

    /// Evaluates the full symmetric `N x N` Hessian matrix using `N` basis Hessian-vector products
    /// (`2N` reverse sweeps, `O(N)` memory instead of `Dual2`'s `O(N^2)` per-node storage).
    ///
    /// # Errors
    ///
    /// Propagates evaluation or dimension errors.
    pub fn hessian_matrix<F>(
        &mut self,
        inputs: &[(VariableId, f64)],
        step: f64,
        mut f: F,
    ) -> Result<Matrix>
    where
        F: FnMut(&[Adjoint]) -> Result<Adjoint>,
    {
        let n = inputs.len();
        if n == 0 {
            return Err(Error::InvalidInput(
                "hessian_matrix requires at least one input variable".into(),
            ));
        }
        let mut flat = vec![0.0; n * n];
        let mut basis = vec![0.0; n];
        for col in 0..n {
            basis[col] = 1.0;
            let hvp = self.hessian_vector_product(inputs, &basis, step, &mut f)?;
            basis[col] = 0.0;
            for (row, &val) in hvp.iter().enumerate() {
                flat[row * n + col] = val;
            }
        }
        // Symmetrise tiny floating-point truncation differences `(H + H^T) / 2`
        let mut sym = vec![0.0; n * n];
        for r in 0..n {
            for c in 0..n {
                sym[r * n + c] = 0.5 * (flat[r * n + c] + flat[c * n + r]);
            }
        }
        Matrix::new(n, n, sym)
    }
}

/// Contiguous fixed-space forward-mode gradient scalar (`D1/CO03`).
///
/// Shares an immutable `Arc<VariableSpace>` across values so binary operations fuse into a flat
/// `Vec<f64>` loop without `BTreeMap` tree traversal.
#[derive(Debug, Clone)]
pub struct DenseDual {
    value: f64,
    gradient: Vec<f64>,
    space: Option<Arc<VariableSpace>>,
}

impl DenseDual {
    /// Creates an untracked constant (`gradient` is empty until combined with a variable).
    pub const fn constant(value: f64) -> Self {
        Self {
            value,
            gradient: Vec::new(),
            space: None,
        }
    }

    /// Creates an independent variable at `id` inside `space`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if `id` is not registered in `space`.
    pub fn variable(space: Arc<VariableSpace>, id: &VariableId, value: f64) -> Result<Self> {
        let slot = space.index_of(id).ok_or_else(|| {
            Error::InvalidInput(format!("variable {id} is not present in VariableSpace"))
        })?;
        let slot_usize = usize::try_from(slot)
            .map_err(|_| Error::InvalidInput("DenseDual slot overflow".into()))?;
        let mut gradient = vec![0.0; space.len()];
        if let Some(entry) = gradient.get_mut(slot_usize) {
            *entry = 1.0;
        }
        Ok(Self {
            value,
            gradient,
            space: Some(space),
        })
    }

    /// Primal scalar value.
    pub const fn value(&self) -> f64 {
        self.value
    }

    /// Dense gradient slice (`empty` for pure constants).
    pub fn gradient(&self) -> &[f64] {
        &self.gradient
    }

    /// Partial derivative with respect to `id`, or `0.0` when absent.
    pub fn derivative(&self, id: &VariableId) -> f64 {
        let Some(space) = &self.space else {
            return 0.0;
        };
        space
            .index_of(id)
            .and_then(|s| usize::try_from(s).ok())
            .and_then(|i| self.gradient.get(i).copied())
            .unwrap_or(0.0)
    }

    fn unary(mut self, value: f64, factor: f64) -> Self {
        self.value = value;
        for g in &mut self.gradient {
            *g *= factor;
        }
        self
    }

    fn binary(self, rhs: Self, value: f64, w_left: f64, w_right: f64) -> Self {
        match (self.space, rhs.space) {
            (None, None) => Self::constant(value),
            (Some(sp), None) => {
                let gradient = self.gradient.into_iter().map(|g| g * w_left).collect();
                Self {
                    value,
                    gradient,
                    space: Some(sp),
                }
            }
            (None, Some(sp)) => {
                let gradient = rhs.gradient.into_iter().map(|g| g * w_right).collect();
                Self {
                    value,
                    gradient,
                    space: Some(sp),
                }
            }
            (Some(sp_l), Some(sp_r)) => {
                if Arc::ptr_eq(&sp_l, &sp_r) || sp_l.ids() == sp_r.ids() {
                    let gradient = self
                        .gradient
                        .iter()
                        .zip(&rhs.gradient)
                        .map(|(l, r)| l * w_left + r * w_right)
                        .collect();
                    Self {
                        value,
                        gradient,
                        space: Some(sp_l),
                    }
                } else {
                    // Merge distinct VariableSpaces deterministically if ever combined
                    let mut merged = (*sp_l).clone();
                    for id in sp_r.ids() {
                        let _ = merged.intern(id.clone());
                    }
                    let mut gradient = vec![0.0; merged.len()];
                    for (idx, &val) in self.gradient.iter().enumerate() {
                        if let Some(entry) = gradient.get_mut(idx) {
                            *entry += val * w_left;
                        }
                    }
                    for (id, &val) in sp_r.ids().iter().zip(&rhs.gradient) {
                        if let Some(slot) =
                            merged.index_of(id).and_then(|s| usize::try_from(s).ok())
                            && let Some(entry) = gradient.get_mut(slot)
                        {
                            *entry += val * w_right;
                        }
                    }
                    Self {
                        value,
                        gradient,
                        space: Some(Arc::new(merged)),
                    }
                }
            }
        }
    }

    /// Exponential `exp(self)`.
    pub fn exp(self) -> Self {
        let v = libm::exp(self.value);
        self.unary(v, v)
    }

    /// Natural logarithm `ln(self)`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidDomain`] when `self.value <= 0.0`.
    pub fn ln(self) -> Result<Self> {
        if self.value <= 0.0 {
            return Err(Error::InvalidDomain(format!(
                "natural logarithm requires a positive value, found {}",
                self.value
            )));
        }
        let inv = 1.0 / self.value;
        let v = libm::log(self.value);
        Ok(self.unary(v, inv))
    }

    /// Square root `sqrt(self)`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidDomain`] when `self.value < 0.0`.
    pub fn sqrt(self) -> Result<Self> {
        if self.value < 0.0 {
            return Err(Error::InvalidDomain(format!(
                "square root requires a non-negative value, found {}",
                self.value
            )));
        }
        let v = libm::sqrt(self.value);
        let d = if v == 0.0 { f64::INFINITY } else { 0.5 / v };
        Ok(self.unary(v, d))
    }

    /// Power `self^exponent`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidDomain`] when non-real.
    pub fn powf(self, exponent: f64) -> Result<Self> {
        let v = libm::pow(self.value, exponent);
        if v.is_nan() && !self.value.is_nan() && !exponent.is_nan() {
            return Err(Error::InvalidDomain(format!(
                "{} raised to {exponent} is not real",
                self.value
            )));
        }
        let d = exponent * libm::pow(self.value, exponent - 1.0);
        Ok(self.unary(v, d))
    }

    /// Absolute value `|self|`.
    pub fn abs(self) -> Self {
        let d = if self.value > 0.0 {
            1.0
        } else if self.value < 0.0 {
            -1.0
        } else {
            0.0
        };
        let v = libm::fabs(self.value);
        self.unary(v, d)
    }

    /// Error function `erf(self)`.
    pub fn erf(self) -> Self {
        let v = libm::erf(self.value);
        let d = 2.0 / std::f64::consts::PI.sqrt() * libm::exp(-self.value * self.value);
        self.unary(v, d)
    }

    /// Standard normal PDF `phi(self)`.
    pub fn normal_pdf(self) -> Self {
        let v = libm::exp(-0.5 * self.value * self.value) / std::f64::consts::TAU.sqrt();
        let d = -self.value * v;
        self.unary(v, d)
    }

    /// Standard normal CDF `Phi(self)`.
    pub fn normal_cdf(self) -> Self {
        let v = 0.5 * (1.0 + libm::erf(self.value / std::f64::consts::SQRT_2));
        let d = libm::exp(-0.5 * self.value * self.value) / std::f64::consts::TAU.sqrt();
        self.unary(v, d)
    }

    /// Sine `sin(self)`.
    pub fn sin(self) -> Self {
        let v = libm::sin(self.value);
        let d = libm::cos(self.value);
        self.unary(v, d)
    }

    /// Cosine `cos(self)`.
    pub fn cos(self) -> Self {
        let v = libm::cos(self.value);
        let d = -libm::sin(self.value);
        self.unary(v, d)
    }

    /// Quadrant-preserving `atan2(self, other)`.
    pub fn atan2(self, other: Self) -> Self {
        let denom = self.value * self.value + other.value * other.value;
        let v = libm::atan2(self.value, other.value);
        if denom == 0.0 {
            return Self::constant(v);
        }
        let wy = other.value / denom;
        let wx = -self.value / denom;
        self.binary(other, v, wy, wx)
    }
}

impl PartialEq for DenseDual {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl PartialOrd for DenseDual {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        self.value.partial_cmp(&other.value)
    }
}

impl Add for DenseDual {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        let v = self.value + rhs.value;
        self.binary(rhs, v, 1.0, 1.0)
    }
}

impl Sub for DenseDual {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self::Output {
        let v = self.value - rhs.value;
        self.binary(rhs, v, 1.0, -1.0)
    }
}

impl Mul for DenseDual {
    type Output = Self;

    fn mul(self, rhs: Self) -> Self::Output {
        let lv = self.value;
        let rv = rhs.value;
        self.binary(rhs, lv * rv, rv, lv)
    }
}

impl Div for DenseDual {
    type Output = Self;

    fn div(self, rhs: Self) -> Self::Output {
        let lv = self.value;
        let inv = 1.0 / rhs.value;
        self.binary(rhs, lv * inv, inv, -lv * inv * inv)
    }
}

impl Neg for DenseDual {
    type Output = Self;

    fn neg(self) -> Self::Output {
        let v = -self.value;
        self.unary(v, -1.0)
    }
}

impl crate::sealed::Sealed for DenseDual {}

impl Real for DenseDual {
    fn from_f64(value: f64) -> Self {
        Self::constant(value)
    }

    fn value(&self) -> f64 {
        Self::value(self)
    }

    fn exp(self) -> Self {
        Self::exp(self)
    }

    fn ln(self) -> Result<Self> {
        Self::ln(self)
    }

    fn sqrt(self) -> Result<Self> {
        Self::sqrt(self)
    }

    fn powf(self, exponent: f64) -> Result<Self> {
        Self::powf(self, exponent)
    }

    fn abs(self) -> Self {
        Self::abs(self)
    }

    fn erf(self) -> Self {
        Self::erf(self)
    }

    fn normal_pdf(self) -> Self {
        Self::normal_pdf(self)
    }

    fn normal_cdf(self) -> Self {
        Self::normal_cdf(self)
    }

    fn sin(self) -> Self {
        Self::sin(self)
    }

    fn cos(self) -> Self {
        Self::cos(self)
    }

    fn atan2(self, other: Self) -> Self {
        Self::atan2(self, other)
    }
}
