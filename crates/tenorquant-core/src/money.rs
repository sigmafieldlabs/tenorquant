//! Amounts paired with an immutable currency.

use serde::{Deserialize, Serialize};

use crate::{Currency, Error, Real, Result};

/// An amount in one currency, in whole currency units rather than minor units.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Money<T: Real> {
    amount: T,
    currency: Currency,
}

impl<T: Real> Money<T> {
    /// Creates an amount in `currency`.
    pub fn new(amount: T, currency: Currency) -> Self {
        Self { amount, currency }
    }

    /// Returns the amount in whole currency units.
    pub fn amount(&self) -> &T {
        &self.amount
    }

    /// Returns the amount's currency.
    pub fn currency(&self) -> Currency {
        self.currency
    }

    /// Adds two amounts in the same currency.
    ///
    /// # Errors
    ///
    /// Returns [`Error::CurrencyMismatch`] when the currencies differ.
    pub fn checked_add(self, rhs: Self) -> Result<Self> {
        self.ensure_currency(rhs.currency)?;
        Ok(Self::new(self.amount + rhs.amount, self.currency))
    }

    /// Subtracts two amounts in the same currency.
    ///
    /// # Errors
    ///
    /// Returns [`Error::CurrencyMismatch`] when the currencies differ.
    pub fn checked_sub(self, rhs: Self) -> Result<Self> {
        self.ensure_currency(rhs.currency)?;
        Ok(Self::new(self.amount - rhs.amount, self.currency))
    }

    /// Multiplies the amount by a scalar without changing its currency.
    pub fn multiply(self, factor: T) -> Self {
        Self::new(self.amount * factor, self.currency)
    }

    /// Negates the amount without changing its currency.
    pub fn negate(self) -> Self {
        Self::new(-self.amount, self.currency)
    }

    fn ensure_currency(&self, other: Currency) -> Result<()> {
        if self.currency == other {
            return Ok(());
        }
        Err(Error::CurrencyMismatch {
            left: self.currency.code(),
            right: other.code(),
        })
    }
}
