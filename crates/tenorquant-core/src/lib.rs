//! Foundational scalar types, automatic differentiation, identifiers, and errors for TenorQuant.
//!
//! The crate performs no input or output and supports `wasm32-unknown-unknown`. Expected failures
//! use [`Result`]. Arithmetic on differentiated values combines derivative variables in stable
//! identifier order.

mod adjoint;
mod asset_types;
mod bspline;
mod calendar;
mod currency;
mod date;
mod day_count;
mod diagnostics;
mod dual;
mod dual2;
mod error;
mod id;
mod interpolation;
mod linalg;
mod matrix;
mod money;
mod numeric;
mod optimise;
pub mod parallel;
mod quadrature;
mod real;
mod rng;
mod roots;
mod schedule;
mod sealed;
mod stats;
mod tenor;
mod variable;

pub use adjoint::{
    Adjoint, AdjointGradient, AdjointTape, DenseDual, TapeCheckpoint, TapeScope, VariableSpace,
};
pub use asset_types::{
    ContractMonth, DimensionFamily, LmePromptRule, Quantity, UnitOfMeasure, resolve_lme_prompt_date,
};
pub use bspline::BSpline;
pub use calendar::{
    BusinessDayConvention, Calendar, CalendarCoverage, CalendarId, CalendarIdTag, HolidayRule,
    NthWeekday, WeekendSubstitution,
};
pub use currency::Currency;
pub use date::{Date, Weekday, days_in_month, is_leap_year};
pub use day_count::{DayCount, DayCountContext};
pub use diagnostics::{
    Diagnostic, DiagnosticCode, DiagnosticCodeTag, Diagnostics, LogLevel, Logger, Severity,
    diagnostic_code,
};
pub use dual::Dual;
pub use dual2::Dual2;
pub use error::{Error, Result};
pub use id::StrongId;
pub use interpolation::{CubicSpline, Extrapolation, Interpolation};
pub use linalg::{solve_banded, solve_dense, solve_tridiagonal};
pub use matrix::{
    LeastSquaresSolution, Matrix, Svd, least_squares_qr, least_squares_svd, parameter_sensitivity,
};
pub use money::Money;
pub use numeric::{Tolerance, compensated_sum, is_close};
pub use optimise::{LeastSquaresMethod, OptimisationResult, OptimiserOptions, least_squares};
pub use quadrature::{
    adaptive_simpson, gauss_hermite_nodes_weights, gauss_legendre_nodes_weights,
    integrate_gauss_legendre, integrate_standard_normal,
};
pub use real::{Real, ResidualScalar};
pub use rng::{BrownianBridge, Pcg64, SobolGenerator, inverse_normal_cdf};
pub use roots::{RootResult, brent, newton};
pub use schedule::{
    CalendarCoveragePolicy, CollapsedPeriodPolicy, Frequency, GenerationDirection, RollConvention,
    Schedule, ScheduleConventions, SchedulePeriod, SchedulePolicy, ScheduleSpec, StubConvention,
    make_schedule, make_schedule_with_conventions, make_schedule_with_policy,
};
pub use stats::{
    BasisKind, BasisRegression, SampleStats, evaluate_1d_basis, evaluate_nd_basis,
    simulate_deterministic_mc,
};
pub use tenor::Tenor;
pub use variable::VariableId;
