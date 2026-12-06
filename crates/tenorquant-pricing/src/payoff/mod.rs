//! Versioned structured-payoff language (`PR02`): closed AST, observable registry, recursive-descent
//! parser/formatter, causal static analyzer, Savine–Andreasen indicator smoothing, and generic
//! `Real` evaluator (`f64`, `Dual`, `Dual2`, `DenseDual`, `Adjoint`).

mod analysis;
mod ast;
mod eval;
mod parser;

pub use analysis::{PayoffAnalysis, analyse_payoff};
pub use ast::{
    BinaryOp, CompareOp, Cond, Expr, ObservableKind, ObservableRegistry, ObservableSpec,
    PAYOFF_SCHEMA_VERSION, Payoff, PayoffEvent, PayoffTemplate, Stmt, UnaryOp,
};
pub use eval::{
    PayoffEvaluation, PayoffPathProvider, SharpAndSmoothedPv, SmoothingConfig, evaluate_payoff,
    evaluate_payoff_sharp_and_smoothed, smooth_heaviside,
};
pub use parser::{PayoffParseError, format_payoff, parse_payoff};
