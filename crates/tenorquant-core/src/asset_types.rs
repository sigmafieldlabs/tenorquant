//! Listed contract months (`F/G/H/J/K/M/N/Q/U/V/X/Z`), physical units of measure with dimensional
//! conversion, and London Metal Exchange (`LME`) prompt-date resolution (`CO01` / `CO02`).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::{BusinessDayConvention, Calendar, Date, Error, Result, Weekday, days_in_month};

/// Delivery / expiration contract month (`(year, month)` with `month` in `1..=12`, `CO02`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ContractMonth {
    /// Four-digit Gregorian calendar year (e.g. `2027`).
    pub year: i32,
    /// Calendar month in `1..=12` (`1` = January / `F`, `12` = December / `Z`).
    pub month: u8,
}

impl ContractMonth {
    /// Standard futures month letters (`F, G, H, J, K, M, N, Q, U, V, X, Z`).
    pub const MONTH_LETTERS: [char; 12] =
        ['F', 'G', 'H', 'J', 'K', 'M', 'N', 'Q', 'U', 'V', 'X', 'Z'];

    /// Constructs a validated [`ContractMonth`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidDate`] if `year` lies outside `1900..=2200` or `month` outside `1..=12`.
    pub fn from_ym(year: i32, month: u8) -> Result<Self> {
        if !(1900..=2200).contains(&year) || !(1..=12).contains(&month) {
            return Err(Error::InvalidDate(format!(
                "invalid contract month ({year}, {month}): expected year in 1900..=2200 and month in 1..=12"
            )));
        }
        Ok(Self { year, month })
    }

    /// Standard futures month code letter (`'F'`..=`'Z'`).
    pub fn month_letter(self) -> char {
        Self::MONTH_LETTERS[usize::from(self.month.saturating_sub(1)) % 12]
    }

    /// Compact exchange code (`"H27"` for `2000..=2099`, or `"YYYY-MM"` outside `2000..=2099`).
    pub fn code(self) -> String {
        if (2000..=2099).contains(&self.year) {
            format!("{}{:02}", self.month_letter(), self.year - 2000)
        } else {
            format!("{:04}-{:02}", self.year, self.month)
        }
    }

    /// Shifts this contract month by `delta_months` (positive or negative).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidDate`] if the shifted year exits `1900..=2200`.
    pub fn offset_months(self, delta_months: i32) -> Result<Self> {
        let total = self.year * 12 + (i32::from(self.month) - 1) + delta_months;
        let new_year = total.div_euclid(12);
        let new_month = (total.rem_euclid(12) + 1) as u8;
        Self::from_ym(new_year, new_month)
    }

    /// First calendar day of this contract month.
    ///
    /// # Errors
    ///
    /// Propagates date errors.
    pub fn first_day(self) -> Result<Date> {
        Date::from_ymd(self.year, u32::from(self.month), 1)
    }

    /// Last calendar day of this contract month.
    ///
    /// # Errors
    ///
    /// Propagates date errors.
    pub fn last_day(self) -> Result<Date> {
        let dim = days_in_month(self.year, u32::from(self.month))?;
        Date::from_ymd(self.year, u32::from(self.month), dim)
    }
}

impl fmt::Display for ContractMonth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.code())
    }
}

impl FromStr for ContractMonth {
    type Err = Error;

    /// Parses `"H27"` (`<LETTER><YY>`), `"H2027"` (`<LETTER><YYYY>`), or `"2027-03"` (`YYYY-MM`).
    fn from_str(s: &str) -> Result<Self> {
        let trimmed = s.trim();
        if let Some((y_str, m_str)) = trimmed.split_once('-') {
            let y: i32 = y_str
                .parse()
                .map_err(|_| Error::InvalidDate(format!("invalid contract year in {s:?}")))?;
            let m: u8 = m_str
                .parse()
                .map_err(|_| Error::InvalidDate(format!("invalid contract month in {s:?}")))?;
            return Self::from_ym(y, m);
        }
        let bytes = trimmed.as_bytes();
        if bytes.len() != 3 && bytes.len() != 5 {
            return Err(Error::InvalidDate(format!(
                "contract month {s:?} must be <LETTER><YY> (e.g. H27), <LETTER><YYYY>, or YYYY-MM"
            )));
        }
        let month: u8 = match bytes[0].to_ascii_uppercase() {
            b'F' => 1,
            b'G' => 2,
            b'H' => 3,
            b'J' => 4,
            b'K' => 5,
            b'M' => 6,
            b'N' => 7,
            b'Q' => 8,
            b'U' => 9,
            b'V' => 10,
            b'X' => 11,
            b'Z' => 12,
            _ => {
                return Err(Error::InvalidDate(format!(
                    "unknown futures month code letter in {s:?}"
                )));
            }
        };
        let year_str = std::str::from_utf8(&bytes[1..])
            .map_err(|_| Error::InvalidDate(format!("non-ASCII year in {s:?}")))?;
        let raw_year: i32 = year_str
            .parse()
            .map_err(|_| Error::InvalidDate(format!("invalid year digits in {s:?}")))?;
        let year = if bytes.len() == 3 {
            2000 + raw_year
        } else {
            raw_year
        };
        Self::from_ym(year, month)
    }
}

/// Physical or contract dimension family governing unit conversions (`CO01` / `PR01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DimensionFamily {
    /// Liquid/petroleum volume (`Barrel`, `Gallon`, `CubicMeter`).
    Volume,
    /// Physical weight/mass (`MetricTon`, `ShortTon`, `Kilogram`, `Pound`, `TroyOunce`).
    Mass,
    /// Thermal/electrical energy (`MMBtu`, `Therm`, `MegawattHour`, `Gigajoule`).
    Energy,
    /// Agricultural volume (`Bushel`).
    AgriculturalBushel,
    /// Equity shares.
    Share,
    /// Index points.
    IndexPoint,
    /// Standardised exchange contracts.
    Contract,
}

/// Physical or financial unit of measure (`CO01` / `DA01` / `PR01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum UnitOfMeasure {
    /// US petroleum barrel (`42` US gallons, `0.158987294928` m^3).
    Barrel,
    /// US liquid gallon (`1/42` barrel).
    Gallon,
    /// Cubic meter (`1000` liters).
    CubicMeter,
    /// Metric ton / tonne (`1000` kg, `2204.62262185` lb).
    MetricTon,
    /// US short ton (`2000` lb, `907.18474` kg).
    ShortTon,
    /// Kilogram (`1` kg).
    Kilogram,
    /// Avoirdupois pound (`0.45359237` kg).
    Pound,
    /// Troy ounce for precious metals (`0.0311034768` kg).
    TroyOunce,
    /// Million British thermal units (`10` therms, `1.05505585` GJ).
    MmBtu,
    /// Natural-gas therm (`0.1` MMBtu).
    Therm,
    /// Megawatt-hour (`3.6` GJ).
    MegawattHour,
    /// Gigajoule (`1` GJ).
    Gigajoule,
    /// Agricultural bushel.
    Bushel,
    /// Single equity share.
    Share,
    /// Single equity/commodity index point.
    IndexPoint,
    /// Listed futures/option contract lot.
    Contract,
}

impl UnitOfMeasure {
    /// Returns the [`DimensionFamily`] of this unit.
    pub fn dimension(self) -> DimensionFamily {
        match self {
            Self::Barrel | Self::Gallon | Self::CubicMeter => DimensionFamily::Volume,
            Self::MetricTon | Self::ShortTon | Self::Kilogram | Self::Pound | Self::TroyOunce => {
                DimensionFamily::Mass
            }
            Self::MmBtu | Self::Therm | Self::MegawattHour | Self::Gigajoule => {
                DimensionFamily::Energy
            }
            Self::Bushel => DimensionFamily::AgriculturalBushel,
            Self::Share => DimensionFamily::Share,
            Self::IndexPoint => DimensionFamily::IndexPoint,
            Self::Contract => DimensionFamily::Contract,
        }
    }

    /// Factor to canonical base unit within the same [`DimensionFamily`]
    /// (`Gallon` for `Volume`, `Kilogram` for `Mass`, `Gigajoule` for `Energy`, `1.0` otherwise).
    fn base_factor(self) -> f64 {
        match self {
            Self::Gallon => 1.0,
            Self::Barrel => 42.0,
            Self::CubicMeter => 264.172_052_358_148_4,
            Self::Kilogram => 1.0,
            Self::MetricTon => 1000.0,
            Self::ShortTon => 907.184_74,
            Self::Pound => 0.453_592_37,
            Self::TroyOunce => 0.031_103_476_8,
            Self::Gigajoule => 1.0,
            Self::MmBtu => 1.055_055_852_62,
            Self::Therm => 0.105_505_585_262,
            Self::MegawattHour => 3.6,
            Self::Bushel | Self::Share | Self::IndexPoint | Self::Contract => 1.0,
        }
    }

    /// Multiplicative conversion factor from `self` to `target` (`q_target = q_self * factor`), or
    /// an error if `self` and `target` belong to incompatible [`DimensionFamily`]s.
    ///
    /// Note: converting a *price* quoted per `self` into a price quoted per `target` divides by
    /// `conversion_factor_to(target)`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] when `self.dimension() != target.dimension()`.
    pub fn conversion_factor_to(self, target: Self) -> Result<f64> {
        if self == target {
            return Ok(1.0);
        }
        if self.dimension() != target.dimension() {
            return Err(Error::InvalidInput(format!(
                "cannot convert {self:?} ({:?}) to {target:?} ({:?})",
                self.dimension(),
                target.dimension()
            )));
        }
        Ok(self.base_factor() / target.base_factor())
    }
}

/// Finite quantity tagged with an explicit [`UnitOfMeasure`] (`PR01`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Quantity {
    /// Quantity magnitude.
    pub amount: f64,
    /// Unit of measure.
    pub unit: UnitOfMeasure,
}

impl Quantity {
    /// Creates a finite [`Quantity`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if `amount` is non-finite.
    pub fn new(amount: f64, unit: UnitOfMeasure) -> Result<Self> {
        if !amount.is_finite() {
            return Err(Error::InvalidInput("Quantity amount must be finite".into()));
        }
        Ok(Self { amount, unit })
    }

    /// Converts this quantity into `target_unit` within the same [`DimensionFamily`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if dimensions are incompatible.
    pub fn convert_to(self, target_unit: UnitOfMeasure) -> Result<Self> {
        let factor = self.unit.conversion_factor_to(target_unit)?;
        Self::new(self.amount * factor, target_unit)
    }
}

/// London Metal Exchange (`LME`) prompt-date rule (`CO02` / `CM01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LmePromptRule {
    /// LME Cash prompt (`T + 2` LME business days, rolled forward if USD settlement is closed).
    Cash,
    /// LME rolling 3-Month (`3M`) prompt: same calendar day `+ 3` months (clamped to month-end),
    /// Saturday rolled to preceding Friday (or following Monday if Friday is an LME holiday or
    /// crosses into the prior month), Sunday/holiday rolled `ModifiedFollowing` on joint LME/USD.
    ThreeMonth,
    /// Monthly LME 3rd-Wednesday prompt for `contract_month`, rolled `ModifiedFollowing` on joint LME/USD.
    ThirdWednesday {
        /// Prompt contract month.
        contract_month: ContractMonth,
    },
}

fn is_valid_lme_prompt(
    d: Date,
    lme_calendar: &Calendar,
    usd_calendar: Option<&Calendar>,
) -> Result<bool> {
    if !lme_calendar.is_business_day(d)? {
        return Ok(false);
    }
    lme_calendar.validate_coverage(d)?;
    if let Some(usd) = usd_calendar {
        usd.validate_coverage(d)?;
        if !usd.is_business_day(d)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn roll_modified_following_joint(
    start: Date,
    lme_calendar: &Calendar,
    usd_calendar: Option<&Calendar>,
) -> Result<Date> {
    let orig_month = start.month();
    let mut cur = start;
    while !is_valid_lme_prompt(cur, lme_calendar, usd_calendar)? {
        cur = cur.add_days(1)?;
    }
    if cur.month() != orig_month {
        cur = start;
        while !is_valid_lme_prompt(cur, lme_calendar, usd_calendar)? {
            cur = cur.add_days(-1)?;
        }
    }
    Ok(cur)
}

/// Resolves an official London Metal Exchange (`LME`) prompt date from `trade_date` (`CO02`).
///
/// # Errors
///
/// Propagates calendar coverage or date arithmetic errors.
pub fn resolve_lme_prompt_date(
    trade_date: Date,
    rule: LmePromptRule,
    lme_calendar: &Calendar,
    usd_calendar: Option<&Calendar>,
) -> Result<Date> {
    lme_calendar.validate_coverage(trade_date)?;
    match rule {
        LmePromptRule::Cash => {
            let mut d = trade_date;
            let mut steps = 0;
            while steps < 2 {
                d = d.add_days(1)?;
                lme_calendar.validate_coverage(d)?;
                if lme_calendar.is_business_day(d)? {
                    steps += 1;
                }
            }
            while !is_valid_lme_prompt(d, lme_calendar, usd_calendar)? {
                d = d.add_days(1)?;
            }
            Ok(d)
        }
        LmePromptRule::ThreeMonth => {
            let total_m = trade_date.year() * 12 + (trade_date.month() as i32 - 1) + 3;
            let target_y = total_m.div_euclid(12);
            let target_m = (total_m.rem_euclid(12) + 1) as u32;
            let max_d = days_in_month(target_y, target_m)?;
            let raw = Date::from_ymd(target_y, target_m, trade_date.day().min(max_d))?;
            if raw.weekday()? == Weekday::Saturday {
                let fri = raw.add_days(-1)?;
                if fri.month() == target_m && is_valid_lme_prompt(fri, lme_calendar, usd_calendar)?
                {
                    return Ok(fri);
                }
            }
            roll_modified_following_joint(raw, lme_calendar, usd_calendar)
        }
        LmePromptRule::ThirdWednesday { contract_month } => {
            let wed = Date::nth_weekday(
                contract_month.year,
                u32::from(contract_month.month),
                Weekday::Wednesday,
                3,
            )?;
            let adj = lme_calendar.adjust(wed, BusinessDayConvention::ModifiedFollowing)?;
            roll_modified_following_joint(adj, lme_calendar, usd_calendar)
        }
    }
}
