//! Mark-to-market cross-currency reset conventions.

use tenorquant_core::Date;

/// One quote-notional reset with separate FX-fixing and cashflow dates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MtmReset {
    /// Date on which the quote-notional difference is cash-settled.
    pub payment_date: Date,
    /// Date used to observe or project the reset FX rate; normally payment date minus two
    /// business days under the applicable fixing calendar.
    pub fixing_date: Date,
}
