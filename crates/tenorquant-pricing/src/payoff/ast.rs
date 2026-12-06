//! Closed, versioned Abstract Syntax Tree (`AST`) and asset-neutral observable registry for
//! structured payoffs (`PR02`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tenorquant_core::{Currency, Date};
use tenorquant_data::IndexId;
use tenorquant_market::Result;

/// Current schema version for [`Payoff`].
pub const PAYOFF_SCHEMA_VERSION: u32 = 1;

/// Asset-neutral category of a market observable referenced in a [`Payoff`] (`PR02`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ObservableKind {
    /// Underlying asset spot price (`S_t`).
    Spot,
    /// Spot foreign-exchange rate (`FX_t`, e.g. `FX.EURUSD`).
    FxRate,
    /// Benchmark floating-rate index fixing (e.g. `USD-SOFR`, `EUR-EURIBOR-6M`).
    RateFixing,
    /// Constant-maturity par swap rate (e.g. `CMS.USD.10Y`).
    SwapRate,
    /// Consumer price / inflation index level (e.g. `CPI.USCPI`).
    InflationIndex,
    /// Credit default indicator (`1.0` if defaulted by date, else `0.0`).
    DefaultIndicator,
    /// Custom model observable.
    Custom,
}

/// Metadata binding a symbolic observable name in [`Expr::Observe`] to historical [`IndexId`]
/// fixings and currency conventions (`PR02`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ObservableSpec {
    /// Canonical symbolic identifier used inside `observe("...", date)` expressions.
    pub id: String,
    /// Economic category of the observable.
    pub kind: ObservableKind,
    /// Optional [`IndexId`] used to resolve realized historical fixings on `date < valuation`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index_id: Option<IndexId>,
    /// Optional associated currency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<Currency>,
}

/// Deterministic registry of [`ObservableSpec`] entries used during payoff static analysis and
/// historical fixing resolution (`PR02`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ObservableRegistry {
    specs: BTreeMap<String, ObservableSpec>,
}

impl ObservableRegistry {
    /// Creates an empty [`ObservableRegistry`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `spec` keyed by `spec.id`.
    pub fn register(&mut self, spec: ObservableSpec) {
        self.specs.insert(spec.id.clone(), spec);
    }

    /// Builder helper registering `spec`.
    pub fn with_observable(mut self, spec: ObservableSpec) -> Self {
        self.register(spec);
        self
    }

    /// Looks up an [`ObservableSpec`] by symbolic name.
    pub fn get(&self, id: &str) -> Option<&ObservableSpec> {
        self.specs.get(id)
    }

    /// Returns an iterator over all registered [`ObservableSpec`] entries in deterministic key order.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &ObservableSpec)> {
        self.specs.iter()
    }
}

/// Unary mathematical operator in [`Expr::Unary`] (`PR02`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum UnaryOp {
    /// Arithmetic negation `-x`.
    Neg,
    /// Absolute value `|x|`.
    Abs,
    /// Natural exponential `exp(x)`.
    Exp,
    /// Natural logarithm `ln(x)`.
    Ln,
    /// Square root `sqrt(x)`.
    Sqrt,
}

/// Binary mathematical operator in [`Expr::Binary`] (`PR02`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum BinaryOp {
    /// Addition `a + b`.
    Add,
    /// Subtraction `a - b`.
    Sub,
    /// Multiplication `a * b`.
    Mul,
    /// Division `a / b`.
    Div,
    /// Minimum `min(a, b)`.
    Min,
    /// Maximum `max(a, b)`.
    Max,
    /// Constant-exponent power `pow(a, b)`.
    Pow,
}

/// Scalar relational comparison operator in [`Cond::Compare`] (`PR02`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CompareOp {
    /// Strictly less than (`<`).
    Lt,
    /// Less than or equal to (`<=`).
    Le,
    /// Strictly greater than (`>`).
    Gt,
    /// Greater than or equal to (`>=`).
    Ge,
}

/// Pure scalar expression node in a [`Payoff`] (`PR02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Expr {
    /// Finite literal floating-point constant.
    Const {
        /// Literal numeric value.
        value: f64,
    },
    /// Reference to a local `let` binding or persistent `state` register.
    Var {
        /// Identifier name.
        name: String,
    },
    /// Observation of a named market observable on `date` (`date <= decision_date`).
    Observe {
        /// Symbolic observable name.
        observable: String,
        /// Observation / fixing date.
        date: Date,
    },
    /// Unary mathematical operation.
    Unary {
        /// Operator kind.
        unary_op: UnaryOp,
        /// Operand expression.
        arg: Box<Expr>,
    },
    /// Binary mathematical operation.
    Binary {
        /// Operator kind.
        binary_op: BinaryOp,
        /// Left-hand expression.
        left: Box<Expr>,
        /// Right-hand expression.
        right: Box<Expr>,
    },
    /// Conditional blend `select(cond, then_expr, else_expr)` supporting smooth Savine–Andreasen AD!
    Select {
        /// Condition controlling the branch weight `w in [0, 1]`.
        cond: Box<Cond>,
        /// Expression weighted by `w` when `cond` holds.
        then_expr: Box<Expr>,
        /// Expression weighted by `1 - w` when `cond` fails.
        else_expr: Box<Expr>,
    },
}

impl Expr {
    /// Literal constant helper.
    pub fn constant(value: f64) -> Self {
        Self::Const { value }
    }

    /// Variable reference helper.
    pub fn var(name: impl Into<String>) -> Self {
        Self::Var { name: name.into() }
    }

    /// Observable lookup helper.
    pub fn observe(observable: impl Into<String>, date: Date) -> Self {
        Self::Observe {
            observable: observable.into(),
            date,
        }
    }

    /// Binary expression helper.
    pub fn binary(binary_op: BinaryOp, left: Self, right: Self) -> Self {
        Self::Binary {
            binary_op,
            left: Box::new(left),
            right: Box::new(right),
        }
    }
}

/// Boolean / smooth-indicator condition node in a [`Payoff`] (`PR02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "cond", rename_all = "snake_case")]
pub enum Cond {
    /// Relational comparison `left op right`.
    Compare {
        /// Relational operator.
        cmp_op: CompareOp,
        /// Left scalar expression.
        left: Expr,
        /// Right scalar expression.
        right: Expr,
    },
    /// Range-inclusion indicator `lower <= value <= upper` (used in range accruals and KIKO corridors).
    Between {
        /// Observed value expression.
        value: Expr,
        /// Lower corridor bound.
        lower: Expr,
        /// Upper corridor bound.
        upper: Expr,
    },
    /// Logical conjunction (`w_left * w_right` under smoothing).
    And {
        /// Left condition.
        left: Box<Cond>,
        /// Right condition.
        right: Box<Cond>,
    },
    /// Logical disjunction (`w_left + w_right - w_left * w_right` under smoothing).
    Or {
        /// Left condition.
        left: Box<Cond>,
        /// Right condition.
        right: Box<Cond>,
    },
    /// Logical negation (`1 - w` under smoothing).
    Not {
        /// Inner condition.
        arg: Box<Cond>,
    },
}

/// Imperative statement inside a [`PayoffEvent`] (`PR02`).
///
/// Loops, unbounded recursion, and external I/O are structurally impossible because [`Stmt`] is a
/// closed finite tree evaluated chronologically per event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "stmt", rename_all = "snake_case")]
pub enum Stmt {
    /// Immutable event-local variable binding `let name = value;`.
    Let {
        /// Local variable name.
        name: String,
        /// Assigned expression.
        value: Expr,
    },
    /// Updates a persistent cross-event state register `set name = value;`.
    SetState {
        /// Persistent state register name (must be declared in `Payoff::initial_state`).
        name: String,
        /// Updated expression value.
        value: Expr,
    },
    /// Schedules cashflow `amount` in `currency` paid on `payment_date` (`>= decision_date`).
    Pay {
        /// Cashflow amount expression.
        amount: Expr,
        /// Payment currency.
        currency: Currency,
        /// Cash settlement date.
        payment_date: Date,
    },
    /// Conditional block (`if cond { then_body } else { else_body }`).
    ///
    /// Under indicator smoothing, both branches are evaluated and blended by the smooth indicator
    /// weight `w in [0, 1]` so pathwise AD derivatives across barriers/TARNs remain continuous!
    If {
        /// Branch condition.
        cond: Cond,
        /// Statements executed with weight `w`.
        then_body: Vec<Stmt>,
        /// Statements executed with weight `1 - w`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        else_body: Vec<Stmt>,
    },
    /// Terminates all subsequent payoff events (knock-out, autocall, TARN/TARF redemption).
    Terminate,
}

/// Chronological decision date and its ordered statement block (`PR02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PayoffEvent {
    /// Observation / decision date governing causal observable access (`observe.date <= decision_date`).
    pub decision_date: Date,
    /// Ordered statements executed on `decision_date` while the product remains alive.
    pub statements: Vec<Stmt>,
}

/// Versioned, self-contained structured-payoff program (`PR02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Payoff {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Canonical payoff or trade-template name.
    pub name: String,
    /// Reporting currency for present-value aggregation.
    pub reporting_currency: Currency,
    /// Collateral currency used for discount-curve routing.
    pub collateral_currency: Currency,
    /// Initial values of persistent cross-event state registers (`paid`, `alive_weight`, `prev_coupon`, ...).
    #[serde(default)]
    pub initial_state: BTreeMap<String, f64>,
    /// Chronologically ordered payoff events (`decision_date` non-decreasing).
    pub events: Vec<PayoffEvent>,
}

impl Payoff {
    /// Constructs a new version-1 [`Payoff`].
    pub fn new(
        name: impl Into<String>,
        reporting_currency: Currency,
        collateral_currency: Currency,
        initial_state: BTreeMap<String, f64>,
        events: Vec<PayoffEvent>,
    ) -> Self {
        Self {
            schema_version: PAYOFF_SCHEMA_VERSION,
            name: name.into(),
            reporting_currency,
            collateral_currency,
            initial_state,
            events,
        }
    }
}

/// Reusable structured-product template compiling domain parameters into a canonical [`Payoff`] (`PR02`).
pub trait PayoffTemplate: Send + Sync {
    /// Expands the structured product's parameters and schedules into a validated [`Payoff`] AST.
    ///
    /// # Errors
    ///
    /// Returns an error if schedule dates, barriers, strikes, or notionals are invalid.
    fn expand_payoff(&self) -> Result<Payoff>;
}
