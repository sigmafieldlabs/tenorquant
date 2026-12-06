//! Maturity-matched bond–CDS basis using explicit or internally priced par asset swaps.

use tenorquant_core::Real;
use tenorquant_market::{Error, Market, MarketContext, Result};

use crate::{ParAssetSwap, RiskyBond, StandardCds};

/// A CDS-minus-asset-swap basis report in decimal annual spread units.
#[derive(Debug, Clone, PartialEq)]
pub struct BondCdsBasisReport<T: Real> {
    /// Explicit fair spread of a matching par asset swap.
    pub asset_swap_spread: f64,
    /// Fair running spread of the standard CDS, preserving market AD values.
    pub cds_spread: T,
    /// `cds_spread - asset_swap_spread`.
    pub basis: T,
}

/// Computes `CDS fair spread - par-asset-swap fair spread` for matched risk terms.
///
/// The asset-swap spread is an explicit market or independently calculated input; it is not
/// inferred from a bond-yield spread. The caller must supply a par-asset-swap spread with the same
/// entity, currency, maturity, notional, recovery basis, and valuation conventions as the bond and
/// CDS. This function validates the contract fields it can observe and computes the CDS spread
/// through [`StandardCds::fair_spread`]. Use [`bond_cds_basis_with_asset_swap`] to calculate the
/// spread and preserve its AD dependence internally.
///
/// # Errors
///
/// Returns an error for a non-finite asset-swap spread, mismatched reference-obligation keys,
/// maturities, notionals, or recovery assumptions, and propagates CDS valuation errors.
pub fn bond_cds_basis<T: Real>(
    bond: &RiskyBond,
    cds: &StandardCds,
    asset_swap_spread: f64,
    market: &Market<T>,
    context: &MarketContext,
) -> Result<BondCdsBasisReport<T>> {
    if !asset_swap_spread.is_finite()
        || bond.credit != cds.credit
        || bond.bond.currency != cds.convention.currency
        || bond.bond.schedule.termination_date != cds.maturity
        || bond.bond.notional != cds.notional
        || bond.recovery_rate != cds.recovery_rate
    {
        return Err(Error::InvalidSpecification(
            "bond–CDS basis requires a finite asset-swap spread and matching credit key, currency, maturity, notional, and recovery"
                .into(),
        ));
    }
    let cds_spread = cds.fair_spread(market, context)?;
    let basis = cds_spread.clone() - T::from_f64(asset_swap_spread);
    Ok(BondCdsBasisReport {
        asset_swap_spread,
        cds_spread,
        basis,
    })
}

/// A bond–CDS basis report whose asset-swap spread is calculated internally with full AD values.
#[derive(Debug, Clone, PartialEq)]
pub struct PricedBondCdsBasisReport<T: Real> {
    /// Fair floating spread of the matched new-issue par asset swap.
    pub asset_swap_spread: T,
    /// Fair running spread of the standard CDS.
    pub cds_spread: T,
    /// `cds_spread - asset_swap_spread`, with the approved sign unchanged.
    pub basis: T,
    /// Asset-swap NPV at its calculated fair spread, provided as a repricing diagnostic.
    pub asset_swap_npv: T,
}

/// Prices a matched par asset swap internally and reports `CDS spread - asset-swap spread`.
///
/// The risky bond's clean price supplies the asset swap's price input; no yield-spread substitution
/// is made. The asset swap must reference exactly the same bond as the risky-bond credit view. Its
/// spread and the CDS spread retain independent discount, projection, and survival-curve AD paths.
///
/// # Errors
///
/// Returns an error for mismatched bond, credit, or maturity terms and propagates pricing errors.
pub fn bond_cds_basis_with_asset_swap<T: Real>(
    bond: &RiskyBond,
    cds: &StandardCds,
    asset_swap: &ParAssetSwap,
    market: &Market<T>,
    context: &MarketContext,
) -> Result<PricedBondCdsBasisReport<T>> {
    if asset_swap.bond != bond.bond {
        return Err(Error::InvalidSpecification(
            "asset swap and risky bond must reference identical contractual bond terms".into(),
        ));
    }
    let explicit = bond_cds_basis(bond, cds, 0.0, market, context)?;
    let clean_price = bond.clean_price(market, context)?;
    let asset_swap_spread = asset_swap.fair_spread(clean_price.clone(), market, context)?;
    let valuation = asset_swap.value(clean_price, asset_swap_spread.clone(), market, context)?;
    let basis = explicit.cds_spread.clone() - asset_swap_spread.clone();
    Ok(PricedBondCdsBasisReport {
        asset_swap_spread,
        cds_spread: explicit.cds_spread,
        basis,
        asset_swap_npv: valuation.npv,
    })
}
