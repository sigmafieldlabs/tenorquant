//! Structured errors shared by foundational operations.

/// An error returned by a foundational TenorQuant operation.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// An identifier was empty or had leading or trailing whitespace.
    #[error("invalid identifier {0:?}: enter non-empty text without surrounding whitespace")]
    InvalidIdentifier(String),
    /// A currency code was not three upper-case ASCII letters.
    #[error("invalid currency {0:?}: expected three upper-case ASCII letters")]
    InvalidCurrency(String),
    /// An operation combined different currencies.
    #[error("currency mismatch: cannot combine {left} with {right}")]
    CurrencyMismatch {
        /// The left-hand currency.
        left: String,
        /// The right-hand currency.
        right: String,
    },
    /// A numerical tolerance was invalid.
    #[error("invalid tolerance: relative={relative}, absolute={absolute}")]
    InvalidTolerance {
        /// The requested relative tolerance.
        relative: f64,
        /// The requested absolute tolerance.
        absolute: f64,
    },
    /// A civil date was invalid.
    #[error("invalid date: {0}")]
    InvalidDate(String),
    /// A date calculation left the supported range.
    #[error("date calculation is outside the supported range 0001-01-01 to 9999-12-31")]
    DateOutOfRange,
    /// A tenor was malformed or inconsistent.
    #[error("invalid tenor: {0}")]
    InvalidTenor(String),
    /// A calendar definition or identifier was invalid.
    #[error("invalid calendar: {0}")]
    InvalidCalendar(String),
    /// A schedule definition was invalid or ambiguous.
    #[error("invalid schedule: {0}")]
    InvalidSchedule(String),
    /// A day-count calculation lacked a required convention or context.
    #[error("invalid day count: {0}")]
    InvalidDayCount(String),
    /// A mathematical operation was outside its valid domain.
    #[error("invalid numerical domain: {0}")]
    InvalidDomain(String),
    /// An interpolation request was invalid.
    #[error("interpolation error: {0}")]
    Interpolation(String),
    /// A numerical solve failed.
    #[error("solver error: {0}")]
    Solver(String),
    /// An iterative method did not converge within its iteration limit.
    #[error("algorithm did not converge: {0}")]
    NotConverged(String),
    /// Required data was unavailable.
    #[error("missing data: {0}")]
    MissingData(String),
    /// Input did not satisfy a documented requirement.
    #[error("invalid input: {0}")]
    InvalidInput(String),
}

/// The result of a foundational TenorQuant operation.
pub type Result<T> = std::result::Result<T, Error>;
