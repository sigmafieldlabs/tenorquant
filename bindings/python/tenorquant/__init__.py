"""TenorQuant derivatives pricing, calibration, risk, and analytics (`ADR-0021`)."""

from __future__ import annotations

import json
from array import array
from dataclasses import dataclass
from typing import Any, Callable, Iterable, Mapping

from . import _types as types
from .tenorquant import (
    _Book,
    _Market,
    _Quotes,
    _Report,
    _Trade,
    __version__,
    calibrate_sofr,
    compute_hull_white_wwr_cva_json as _compute_hull_white_wwr_cva_json,
    compute_simm_public_json as _compute_simm_public_json,
    covered_interest_forward,
    dataset_calibrate_desk_market as _dataset_calibrate_desk_market,
    dataset_calibrate_g10_market as _dataset_calibrate_g10_market,
    dataset_desk_book as _dataset_desk_book,
    dataset_desk_next_quotes as _dataset_desk_next_quotes,
    dataset_desk_quotes as _dataset_desk_quotes,
    dataset_equity_and_single_stock_quotes as _dataset_equity_quotes,
    dataset_file as _dataset_file,
    dataset_g10_cross_currency_next_quotes as _dataset_g10_next_quotes,
    dataset_g10_cross_currency_quotes as _dataset_g10_quotes,
    dataset_hybrid_cross_asset_quotes as _dataset_hybrid_quotes,
    dataset_sample_book as _dataset_sample_book,
    dataset_usd_rates_quotes as _dataset_usd_rates_quotes,
    date_add_days,
    discount_factor,
    expand_structured_payoff_json as _expand_structured_payoff_json,
    price_structured_template_json as _price_structured_template_json,
    snapshot_hash,
    validate_payoff_dsl as _validate_payoff_dsl,
    validate_trade_import_json as _validate_trade_import_json,
    inspect_schedule_report_py as _inspect_schedule_report_py,
    analyze_sabr_smile_report_py as _analyze_sabr_smile_report_py,
    run_book_scenarios_report_py as _run_book_scenarios_report_py,
    analyze_book_var_report_py as _analyze_book_var_report_py,
    analyze_credit_event_report_py as _analyze_credit_event_report_py,
    analyze_base_correlation_report_py as _analyze_base_correlation_report_py,
    compare_pricing_engines_report_py as _compare_pricing_engines_report_py,
    analyze_xva_report_py as _analyze_xva_report_py,
    analyze_regulatory_capital_report_py as _analyze_regulatory_capital_report_py,
    analyze_qis_and_hedging_report_py as _analyze_qis_and_hedging_report_py,
)

_VALIDATION_PREFIX = "TQ_VALIDATION_JSON:"
_SHOW_HANDLER: Callable[[str], None] | None = None

try:
    import numpy as _np  # type: ignore[import-not-found]
except ImportError:  # pragma: no cover
    _np = None


def _to_vector(values: list[float]) -> Any:
    if _np is not None:
        return _np.asarray(values, dtype=_np.float64)
    return array("d", values)


def _to_matrix(rows: list[list[float]]) -> Any:
    if _np is not None:
        return _np.asarray(rows, dtype=_np.float64)
    return rows


class ValidationError(ValueError):
    """Multi-issue validation error carrying structured `{path, message}` entries (`ADR-0021`)."""

    issues: list[dict[str, str]]

    def __init__(self, message: str, issues: list[dict[str, str]]) -> None:
        super().__init__(message)
        self.issues = issues


def _call_rust(fn: Callable[..., Any], *args: Any) -> Any:
    try:
        return fn(*args)
    except ValueError as err:
        raw = str(err)
        if raw.startswith(_VALIDATION_PREFIX):
            first_nl = raw.find("\n")
            if first_nl != -1:
                encoded = raw[len(_VALIDATION_PREFIX) : first_nl]
                human = raw[first_nl + 1 :]
            else:
                encoded = raw[len(_VALIDATION_PREFIX) :]
                human = raw
            try:
                issues = json.loads(encoded)
            except json.JSONDecodeError:
                issues = [{"path": "input", "message": human}]
            raise ValidationError(human, issues) from None
        raise


def _to_json_text(payload: Any) -> str:
    if isinstance(payload, str):
        return payload
    if hasattr(payload, "to_dict"):
        return json.dumps(payload.to_dict())
    return json.dumps(payload)


def version() -> str:
    """Returns the installed TenorQuant package version string."""
    return __version__


def set_show_handler(handler: Callable[[str], None] | None) -> None:
    """Installs or clears the HTML report display callback invoked by `Report.show()`."""
    global _SHOW_HANDLER
    _SHOW_HANDLER = handler


class Report:
    """Deterministic 80-column plain-text and light/dark HTML5 + inline SVG report."""

    def __init__(self, inner: _Report) -> None:
        self._inner = inner

    @property
    def title(self) -> str:
        return self._inner.title

    @property
    def subtitle(self) -> str:
        return self._inner.subtitle

    def to_text(self) -> str:
        return self._inner.to_text()

    def __str__(self) -> str:
        return self._inner.to_text()

    def to_html(self) -> str:
        return self._inner.to_html()

    def _repr_html_(self) -> str:
        return self._inner._repr_html_()

    def show(self) -> bool:
        if _SHOW_HANDLER is not None:
            _SHOW_HANDLER(self.to_html())
            return True
        return False


class Quotes:
    """Practitioner market-data and fixing container (`ADR-0021`)."""

    def __init__(self, inner: _Quotes) -> None:
        self._inner = inner

    @classmethod
    def from_pairs(
        cls,
        as_of: str,
        quotes: Mapping[str, float] | Iterable[tuple[str, float]] | Any,
    ) -> Quotes:
        if isinstance(quotes, Mapping):
            pairs = [(str(k), float(v)) for k, v in quotes.items()]
        elif hasattr(quotes, "itertuples"):
            pairs = [(str(row[1]), float(row[2])) for row in quotes.itertuples()]
        else:
            pairs = [(str(k), float(v)) for k, v in quotes]
        return cls(_call_rust(_Quotes.from_pairs, as_of, pairs))

    @classmethod
    def from_csv(cls, as_of: str, csv_text: str) -> Quotes:
        return cls(_call_rust(_Quotes.from_csv, as_of, csv_text))

    @classmethod
    def from_snapshot_json(cls, snapshot_json: str) -> Quotes:
        return cls(_call_rust(_Quotes.from_snapshot_json, snapshot_json))

    def to_snapshot_json(self) -> str:
        return _call_rust(self._inner.to_snapshot_json)

    @property
    def as_of_date(self) -> str:
        return self._inner.as_of_date()

    def hash(self) -> str:
        return self._inner.hash()

    def __len__(self) -> int:
        return len(self._inner)


class Market:
    """Immutable convention-calibrated multi-stage `Market` handle (`ADR-0021`)."""

    def __init__(self, inner: _Market) -> None:
        self._inner = inner

    @classmethod
    def calibrate(
        cls,
        quotes: Quotes,
        *,
        stages: list[Any] | None = None,
        allow_provisional: bool = False,
        spec: Any | None = None,
    ) -> Market:
        if spec is not None:
            spec_text = _to_json_text(spec)
        else:
            stage_dicts = [s.to_dict() if hasattr(s, "to_dict") else s for s in (stages or [])]
            spec_text = json.dumps(
                {
                    "schema_version": 1,
                    "allow_provisional": allow_provisional,
                    "stages": stage_dicts,
                }
            )
        return cls(_call_rust(_Market.calibrate_json, quotes._inner, spec_text))

    @property
    def as_of_date(self) -> str:
        return self._inner.as_of_date()

    def discount_factor(self, currency: str, date: str) -> float:
        return _call_rust(self._inner.discount_factor, currency, date)

    def discount_factors(self, currency: str, dates: Iterable[str]) -> Any:
        vals = _call_rust(self._inner.discount_factors, currency, list(dates))
        return _to_vector(vals)

    def zero_rate(self, currency: str, date: str) -> float:
        return _call_rust(self._inner.zero_rate, currency, date)

    def forward_rate(self, index: str, start: str, end: str) -> float:
        """Returns the simple Act/360 forward rate for `index` over `[start, end)`."""
        return _call_rust(self._inner.forward_rate, index, start, end)

    def fx_spot(self, pair: str) -> float:
        """Returns the calibrated FX spot rate for `pair` (`'EURUSD'` or `'EUR/USD'`)."""
        return _call_rust(self._inner.fx_spot, pair)

    def fx_forward(self, pair: str, settlement: str) -> float:
        """Returns covered-interest-parity FX forward for `pair` on `settlement`."""
        return _call_rust(self._inner.fx_forward, pair, settlement)

    def survival_probability(self, credit_id: str, date: str) -> float:
        """Returns calibrated survival probability `Q(0, date)` for `credit_id`."""
        return _call_rust(self._inner.survival_probability, credit_id, date)

    def swaption_vol(
        self,
        convention: str,
        expiry_years: float,
        swap_tenor_years: float,
        forward: float,
        strike: float,
    ) -> float:
        """Queries calibrated swaption volatility from `convention`'s cube."""
        return _call_rust(
            self._inner.swaption_vol, convention, expiry_years, swap_tenor_years, forward, strike
        )

    def caplet_vol(self, index: str, expiry_years: float, strike: float) -> float:
        """Queries calibrated caplet volatility from `index`'s surface."""
        return _call_rust(self._inner.caplet_vol, index, expiry_years, strike)

    def fx_vol(self, pair: str, expiry: str, strike: float) -> float:
        """Queries calibrated Garman-Kohlhagen FX smile volatility at `(expiry, strike)`."""
        return _call_rust(self._inner.fx_vol, pair, expiry, strike)

    def equity_spot(self, index: str) -> float:
        """Queries calibrated equity or single-stock spot level."""
        return _call_rust(self._inner.equity_spot, index)

    def equity_forward(self, index: str, delivery: str) -> float:
        """Queries arbitrage-free equity forward price `F(0, delivery)`."""
        return _call_rust(self._inner.equity_forward, index, delivery)

    def equity_vol(self, contract_id: str, expiry: str, strike: float) -> float:
        """Queries calibrated SSVI implied volatility for `contract_id` at `(expiry, strike)`."""
        return _call_rust(self._inner.equity_vol, contract_id, expiry, strike)

    def commodity_forward(self, index: str, contract_month: str) -> float:
        """Queries calibrated commodity forward/futures price for `(index, contract_month)`."""
        return _call_rust(self._inner.commodity_forward, index, contract_month)

    def cpi_value(self, cpi_curve_id: str, date: str) -> float:
        """Queries calibrated CPI index level on `date`."""
        return _call_rust(self._inner.cpi_value, cpi_curve_id, date)

    def curve_discount_factor(self, curve_id: str, date: str) -> float:
        """Queries discount factor or value of any named `curve_id` on `date`."""
        return _call_rust(self._inner.curve_discount_factor, curve_id, date)

    def curve_zero_rate(self, curve_id: str, date: str) -> float:
        """Queries continuously compounded Act/365F zero rate of `curve_id` on `date`."""
        return _call_rust(self._inner.curve_zero_rate, curve_id, date)

    def curve_ids(self) -> list[str]:
        """Returns all calibrated curve identifiers in deterministic order."""
        return list(self._inner.curve_ids())

    def report(self) -> Report:
        return Report(self._inner.report())


class _OutcomeDisplayMixin:
    """Forwards `str(result)`, Jupyter `_repr_html_()`, and `result.show()` to `result.report`."""

    report: Report

    def __str__(self) -> str:
        return str(self.report)

    def _repr_html_(self) -> str:
        return self.report._repr_html_()

    def show(self) -> bool:
        return self.report.show()


@dataclass(frozen=True)
class ValuationOutcome(_OutcomeDisplayMixin):
    pv: float
    currency: str
    par_rate_or_spread: float | None
    report: Report


@dataclass(frozen=True)
class RiskOutcome(_OutcomeDisplayMixin):
    pv: float
    currency: str
    quote_keys: list[str]
    delta: Any
    gamma: Any | None
    report: Report
    total_cs01: float = 0.0
    total_jump_to_default: float = 0.0


@dataclass(frozen=True)
class BookValuationOutcome(_OutcomeDisplayMixin):
    total_pv: float
    currency: str
    positions: list[dict[str, Any]]
    report: Report


@dataclass(frozen=True)
class ExplainOutcome(_OutcomeDisplayMixin):
    total_pnl: float
    carry: float
    unexplained: float
    report: Report


def _envelope_dict(
    trade_id: str,
    payload: dict[str, Any],
    *,
    quantity: float = 1.0,
    conversion_pair: str | None = None,
    desk: str | None = None,
    strategy: str | None = None,
    counterparty: str | None = None,
    csa: str | None = None,
    valuation_policy: Any | None = None,
    convention_overrides: Any | None = None,
) -> dict[str, Any]:
    env: dict[str, Any] = {
        "schema_version": 1,
        "trade_id": trade_id,
        "quantity": quantity,
        "metadata": {
            "desk": desk,
            "strategy": strategy,
            "counterparty": counterparty,
            "csa": csa,
        },
        "payload": payload,
    }
    if conversion_pair is not None:
        env["conversion_pair"] = conversion_pair
    if valuation_policy is not None:
        env["valuation_policy"] = (
            valuation_policy.to_dict()
            if hasattr(valuation_policy, "to_dict")
            else valuation_policy
        )
    if convention_overrides is not None:
        env["convention_overrides"] = (
            convention_overrides.to_dict()
            if hasattr(convention_overrides, "to_dict")
            else convention_overrides
        )
    return env


class Trade:
    """Single convention-aware or structured derivative `Trade` (`ADR-0021`)."""

    def __init__(self, inner: _Trade) -> None:
        self._inner = inner

    @classmethod
    def from_json(cls, payload: Any) -> Trade:
        return cls(_call_rust(_Trade.from_json, _to_json_text(payload)))

    @classmethod
    def ois(
        cls,
        trade_id: str,
        convention: str,
        tenor: str,
        *,
        notional: float,
        fixed_rate: float | None = None,
        pay_fixed: bool = True,
        trade_date: str | None = None,
        clearing_profile: str | None = None,
        quantity: float = 1.0,
        conversion_pair: str | None = None,
        desk: str | None = None,
        strategy: str | None = None,
    ) -> Trade:
        payload: dict[str, Any] = {
            "type": "ois",
            "convention": convention,
            "tenor": tenor,
            "notional": notional,
            "pay_fixed": pay_fixed,
        }
        if fixed_rate is not None:
            payload["fixed_rate"] = fixed_rate
        if trade_date is not None:
            payload["trade_date"] = trade_date
        if clearing_profile is not None:
            payload["clearing_profile"] = clearing_profile
        return cls.from_json(
            _envelope_dict(
                trade_id,
                payload,
                quantity=quantity,
                conversion_pair=conversion_pair,
                desk=desk,
                strategy=strategy,
            )
        )

    @classmethod
    def fx_forward(
        cls,
        trade_id: str,
        pair: str,
        settlement_or_tenor: str,
        *,
        base_notional: float,
        fixed_forward: float | None = None,
        trade_date: str | None = None,
        quantity: float = 1.0,
        conversion_pair: str | None = None,
        desk: str | None = None,
        strategy: str | None = None,
    ) -> Trade:
        payload: dict[str, Any] = {
            "type": "fx_forward",
            "pair": pair,
            "settlement_or_tenor": settlement_or_tenor,
            "base_notional": base_notional,
        }
        if fixed_forward is not None:
            payload["fixed_forward"] = fixed_forward
        if trade_date is not None:
            payload["trade_date"] = trade_date
        return cls.from_json(
            _envelope_dict(
                trade_id,
                payload,
                quantity=quantity,
                conversion_pair=conversion_pair,
                desk=desk,
                strategy=strategy,
            )
        )

    @classmethod
    def rfr_xcs(
        cls,
        trade_id: str,
        base_ois_convention: str,
        quote_ois_convention: str,
        tenor: str,
        *,
        base_notional: float,
        base_spread: float | None = None,
        initial_fx_rate: float | None = None,
        pay_base: bool = True,
        clearing_profile: str = "INTERDEALER.RFR.XCS.2D",
        trade_date: str | None = None,
        quantity: float = 1.0,
        conversion_pair: str | None = None,
        desk: str | None = None,
        strategy: str | None = None,
    ) -> Trade:
        payload: dict[str, Any] = {
            "type": "cross_currency_swap",
            "base_ois_convention": base_ois_convention,
            "quote_ois_convention": quote_ois_convention,
            "tenor": tenor,
            "base_notional": base_notional,
            "pay_base": pay_base,
            "clearing_profile": clearing_profile,
        }
        if base_spread is not None:
            payload["base_spread"] = base_spread
        if initial_fx_rate is not None:
            payload["initial_fx_rate"] = initial_fx_rate
        if trade_date is not None:
            payload["trade_date"] = trade_date
        return cls.from_json(
            _envelope_dict(
                trade_id,
                payload,
                quantity=quantity,
                conversion_pair=conversion_pair,
                desk=desk,
                strategy=strategy,
            )
        )

    @classmethod
    def cds(
        cls,
        trade_id: str,
        credit_id: str,
        maturity_or_tenor: str,
        *,
        notional: float,
        coupon: float = 0.01,
        recovery_rate: float = 0.40,
        protection_buyer: bool = True,
        trade_date: str | None = None,
        quantity: float = 1.0,
        conversion_pair: str | None = None,
        desk: str | None = None,
        strategy: str | None = None,
    ) -> Trade:
        payload: dict[str, Any] = {
            "type": "standard_cds",
            "credit_id": credit_id,
            "maturity_or_tenor": maturity_or_tenor,
            "notional": notional,
            "coupon": coupon,
            "recovery_rate": recovery_rate,
            "protection_buyer": protection_buyer,
        }
        if trade_date is not None:
            payload["trade_date"] = trade_date
        return cls.from_json(
            _envelope_dict(
                trade_id,
                payload,
                quantity=quantity,
                conversion_pair=conversion_pair,
                desk=desk,
                strategy=strategy,
            )
        )

    @classmethod
    def swaption(
        cls,
        trade_id: str,
        convention: str,
        expiry_tenor: str,
        swap_tenor: str,
        *,
        notional: float,
        strike: float | None = None,
        payer: bool = True,
        long: bool = True,
        settlement: str = "physical",
        trade_date: str | None = None,
        quantity: float = 1.0,
        desk: str | None = None,
        strategy: str | None = None,
    ) -> Trade:
        payload: dict[str, Any] = {
            "type": "swaption",
            "convention": convention,
            "expiry_tenor": expiry_tenor,
            "swap_tenor": swap_tenor,
            "notional": notional,
            "payer": payer,
            "long": long,
            "settlement": settlement,
        }
        if strike is not None:
            payload["strike"] = strike
        if trade_date is not None:
            payload["trade_date"] = trade_date
        return cls.from_json(_envelope_dict(trade_id, payload, quantity=quantity, desk=desk, strategy=strategy))

    @classmethod
    def fx_option(
        cls,
        trade_id: str,
        pair: str,
        expiry_or_tenor: str,
        *,
        strike: float,
        base_notional: float,
        call: bool = True,
        settlement_currency: str | None = None,
        volatility: float | None = None,
        trade_date: str | None = None,
        quantity: float = 1.0,
        desk: str | None = None,
        strategy: str | None = None,
    ) -> Trade:
        payload: dict[str, Any] = {
            "type": "fx_option",
            "pair": pair,
            "expiry_or_tenor": expiry_or_tenor,
            "strike": strike,
            "base_notional": base_notional,
            "call": call,
        }
        if settlement_currency is not None:
            payload["settlement_currency"] = settlement_currency
        if volatility is not None:
            payload["volatility"] = volatility
        if trade_date is not None:
            payload["trade_date"] = trade_date
        return cls.from_json(_envelope_dict(trade_id, payload, quantity=quantity, desk=desk, strategy=strategy))

    @classmethod
    def index_option(
        cls,
        trade_id: str,
        contract_id: str,
        expiry_or_month: str,
        *,
        strike: float,
        call: bool = True,
        contracts: float = 1.0,
        long: bool = True,
        volatility: float | None = None,
        trade_date: str | None = None,
        quantity: float = 1.0,
        desk: str | None = None,
        strategy: str | None = None,
    ) -> Trade:
        payload: dict[str, Any] = {
            "type": "index_option",
            "contract_id": contract_id,
            "expiry_or_month": expiry_or_month,
            "strike": strike,
            "call": call,
            "contracts": contracts,
            "long": long,
        }
        if volatility is not None:
            payload["volatility"] = volatility
        if trade_date is not None:
            payload["trade_date"] = trade_date
        return cls.from_json(_envelope_dict(trade_id, payload, quantity=quantity, desk=desk, strategy=strategy))

    @classmethod
    def from_payload(
        cls,
        trade_id: str,
        payload: Any,
        *,
        quantity: float = 1.0,
        conversion_pair: str | None = None,
        desk: str | None = None,
        strategy: str | None = None,
        counterparty: str | None = None,
        csa: str | None = None,
        valuation_policy: Any | None = None,
        convention_overrides: Any | None = None,
    ) -> Trade:
        """Constructs a `Trade` from any `"type"`-tagged `TradePayloadSpec` dict or codegen model."""
        raw_payload = payload.to_dict() if hasattr(payload, "to_dict") else dict(payload)
        return cls.from_json(
            _envelope_dict(
                trade_id,
                raw_payload,
                quantity=quantity,
                conversion_pair=conversion_pair,
                desk=desk,
                strategy=strategy,
                counterparty=counterparty,
                csa=csa,
                valuation_policy=valuation_policy,
                convention_overrides=convention_overrides,
            )
        )

    @classmethod
    def structured(cls, template: Any, models: Iterable[Any] = ()) -> Trade:
        tpl_text = _to_json_text(template)
        mdls_list = [m.to_dict() if hasattr(m, "to_dict") else m for m in models]
        return cls(_call_rust(_Trade.structured_json, tpl_text, json.dumps(mdls_list)))

    def with_policy(
        self,
        valuation_policy: Any,
        *,
        convention_overrides: Any | None = None,
    ) -> Trade:
        """Returns a copy of this trade with `valuation_policy` (and optional `convention_overrides`) attached."""
        env = json.loads(self.to_json())
        env["valuation_policy"] = (
            valuation_policy.to_dict()
            if hasattr(valuation_policy, "to_dict")
            else valuation_policy
        )
        if convention_overrides is not None:
            env["convention_overrides"] = (
                convention_overrides.to_dict()
                if hasattr(convention_overrides, "to_dict")
                else convention_overrides
            )
        return Trade.from_json(env)

    def to_json(self) -> str:
        return _call_rust(self._inner.to_json)

    @property
    def id(self) -> str:
        return self._inner.id()

    @property
    def summary(self) -> str:
        """Concise human-readable instrument description."""
        return self._inner.summary()

    def valuation(self, market: Market) -> ValuationOutcome:
        pv, ccy, par, rep = _call_rust(self._inner.valuation, market._inner)
        return ValuationOutcome(pv=pv, currency=ccy, par_rate_or_spread=par, report=Report(rep))

    def risk(self, market: Market, *, gamma: bool = False) -> RiskOutcome:
        pv, ccy, keys, deltas, gm, rep = _call_rust(self._inner.risk, market._inner, gamma)
        return RiskOutcome(
            pv=pv,
            currency=ccy,
            quote_keys=keys,
            delta=_to_vector(deltas),
            gamma=_to_matrix(gm) if gm is not None else None,
            report=Report(rep),
        )


class Book:
    """Ordered multi-currency derivatives `Book` (`ADR-0021`)."""

    def __init__(self, inner: _Book | Iterable[Trade]) -> None:
        if isinstance(inner, _Book):
            self._inner = inner
        else:
            inners = [t._inner for t in inner]
            self._inner = _call_rust(_Book.from_trades, inners)

    @classmethod
    def from_trades(cls, trades: Iterable[Trade]) -> Book:
        inners = [t._inner for t in trades]
        return cls(_call_rust(_Book.from_trades, inners))

    @classmethod
    def from_json(cls, payload: Any) -> Book:
        return cls(_call_rust(_Book.from_json, _to_json_text(payload)))

    @classmethod
    def from_csv(cls, csv_text: str) -> Book:
        return cls(_call_rust(_Book.from_csv, csv_text))

    def to_json(self) -> str:
        return _call_rust(self._inner.to_json)

    def __len__(self) -> int:
        return len(self._inner)

    def valuation(self, market: Market, *, reporting_currency: str = "USD") -> BookValuationOutcome:
        tot, ccy, pos, rep = _call_rust(self._inner.valuation, market._inner, reporting_currency)
        return BookValuationOutcome(
            total_pv=tot,
            currency=ccy,
            positions=[{"trade_id": tid, "native_pv": npv, "pv": rpv} for tid, npv, rpv in pos],
            report=Report(rep),
        )

    def risk(
        self,
        market: Market,
        *,
        reporting_currency: str = "USD",
        gamma: bool = False,
    ) -> RiskOutcome:
        pv, ccy, keys, deltas, gm, cs01, jtd, rep = _call_rust(
            self._inner.risk, market._inner, reporting_currency, gamma
        )
        return RiskOutcome(
            pv=pv,
            currency=ccy,
            quote_keys=keys,
            delta=_to_vector(deltas),
            gamma=_to_matrix(gm) if gm is not None else None,
            report=Report(rep),
            total_cs01=cs01,
            total_jump_to_default=jtd,
        )

    def historical_var(self, pnl: Iterable[float], *, confidence: float = 0.99) -> dict[str, float]:
        conf, var_val, es_val = _call_rust(
            self._inner.historical_var, [float(x) for x in pnl], confidence
        )
        return {"confidence": conf, "var": var_val, "expected_shortfall": es_val}

    def parametric_var(
        self,
        mean_pnl: float,
        variance_pnl: float,
        *,
        confidence: float = 0.99,
    ) -> dict[str, float]:
        """Computes analytic normal Value-at-Risk and Expected Shortfall."""
        conf, var_val, es_val = _call_rust(
            self._inner.parametric_var, float(mean_pnl), float(variance_pnl), confidence
        )
        return {"confidence": conf, "var": var_val, "expected_shortfall": es_val}

    def theta(
        self,
        market: Market,
        target_date: str,
        *,
        reporting_currency: str = "USD",
    ) -> float:
        """Computes roll/carry theta from rolling `market` forward to `target_date`."""
        return float(_call_rust(self._inner.theta, market._inner, target_date, reporting_currency))

    def scenarios(
        self,
        market: Market,
        scenarios: Any,
        *,
        reporting_currency: str = "USD",
    ) -> Report:
        """Evaluates full-recalibration stress scenarios and returns a `Report`."""
        return run_book_scenarios_report(
            self, market, scenarios, reporting_currency=reporting_currency
        )

    def explain(
        self,
        previous_market: Market,
        current_market: Market,
        *,
        reporting_currency: str = "USD",
        second_order: bool = False,
    ) -> ExplainOutcome:
        tot, carry, unexp, rep = _call_rust(
            self._inner.explain,
            previous_market._inner,
            current_market._inner,
            reporting_currency,
            second_order,
        )
        return ExplainOutcome(
            total_pnl=tot,
            carry=carry,
            unexplained=unexp,
            report=Report(rep),
        )

    def report(
        self,
        market: Market,
        next_market: Market | None = None,
        *,
        reporting_currency: str = "USD",
    ) -> Report:
        nxt = next_market._inner if next_market is not None else None
        return Report(_call_rust(self._inner.report, market._inner, nxt, reporting_currency))


class _DatasetsNamespace:
    """Bundled synthetic reference datasets (`ADR-0021`)."""

    @staticmethod
    def file(name: str) -> str:
        return _call_rust(_dataset_file, name)

    @staticmethod
    def desk_quotes() -> Quotes:
        return Quotes(_call_rust(_dataset_desk_quotes))

    @staticmethod
    def desk_next_quotes() -> Quotes:
        return Quotes(_call_rust(_dataset_desk_next_quotes))

    @staticmethod
    def calibrate_desk_market(quotes: Quotes) -> Market:
        return Market(_call_rust(_dataset_calibrate_desk_market, quotes._inner))

    @staticmethod
    def desk_book() -> Book:
        return Book(_call_rust(_dataset_desk_book))

    @staticmethod
    def usd_rates_quotes() -> Quotes:
        return Quotes(_call_rust(_dataset_usd_rates_quotes))

    @staticmethod
    def g10_cross_currency_quotes() -> Quotes:
        return Quotes(_call_rust(_dataset_g10_quotes))

    @staticmethod
    def g10_cross_currency_next_quotes() -> Quotes:
        return Quotes(_call_rust(_dataset_g10_next_quotes))

    @staticmethod
    def calibrate_g10_market(quotes: Quotes) -> Market:
        return Market(_call_rust(_dataset_calibrate_g10_market, quotes._inner))

    @staticmethod
    def sample_book() -> Book:
        return Book(_call_rust(_dataset_sample_book))

    @staticmethod
    def equity_and_single_stock_quotes() -> Quotes:
        return Quotes(_call_rust(_dataset_equity_quotes))

    @staticmethod
    def hybrid_cross_asset_quotes() -> Quotes:
        return Quotes(_call_rust(_dataset_hybrid_quotes))


datasets = _DatasetsNamespace()


def validate_payoff_dsl(script: str) -> str:
    return _call_rust(_validate_payoff_dsl, script)


def expand_structured_payoff_json(template: Any) -> str | None:
    return _call_rust(_expand_structured_payoff_json, _to_json_text(template))


def price_structured_template_json(
    template: Any, models: Iterable[Any] | str, market: Market
) -> float:
    models_text = (
        models
        if isinstance(models, str)
        else json.dumps([m.to_dict() if hasattr(m, "to_dict") else m for m in models])
    )
    return _call_rust(_price_structured_template_json, _to_json_text(template), models_text, market._inner)


def compute_simm_public_json(crif: Any) -> float:
    return _call_rust(_compute_simm_public_json, _to_json_text(crif))


def compute_simm(crif: Any) -> float:
    """Computes ISDA SIMM initial margin (USD) from a CRIF document."""
    return compute_simm_public_json(crif)


def validate_trade_import_json(format_name: str, payload: str) -> str:
    return _call_rust(_validate_trade_import_json, format_name, payload)


def validate_trade_import(format_name: str, payload: Any) -> dict[str, Any]:
    """Validates and normalises a `trade_envelope`, `cdm`, or `fpml` trade payload."""
    text = payload if isinstance(payload, str) else _to_json_text(payload)
    return json.loads(validate_trade_import_json(format_name, text))


def compute_hull_white_wwr_cva_json(spec: Any) -> str:
    return _call_rust(_compute_hull_white_wwr_cva_json, _to_json_text(spec))


def compute_wwr_cva(spec: Any) -> dict[str, Any]:
    """Computes Hull–White (2012) hazard-exposure Wrong-Way-Risk CVA."""
    return json.loads(compute_hull_white_wwr_cva_json(spec))


def price_structured_template(template: Any, models: Iterable[Any] | str, market: Market) -> float:
    """Prices a structured or hybrid template against a calibrated `Market`."""
    return price_structured_template_json(template, models, market)


def inspect_schedule_report(spec: Any) -> Report:
    """Generates an accrual schedule and compares day-count conventions across periods."""
    return Report(_call_rust(_inspect_schedule_report_py, _to_json_text(spec)))


def analyze_sabr_smile_report(spec: Any) -> Report:
    """Evaluates SABR, Shifted-Black, Bachelier, and finite-volume Arbitrage-Free SABR smiles."""
    return Report(_call_rust(_analyze_sabr_smile_report_py, _to_json_text(spec)))


def run_book_scenarios_report(
    book: Book,
    market: Market,
    scenarios: Any,
    *,
    reporting_currency: str = "USD",
) -> Report:
    """Evaluates full-recalibration stress scenarios on `book` and returns a `Report`."""
    return Report(
        _call_rust(
            _run_book_scenarios_report_py,
            book._inner,
            market._inner,
            _to_json_text(scenarios),
            reporting_currency,
        )
    )


def analyze_book_var_report(
    book: Book,
    market: Market,
    spec: Any | None = None,
    *,
    reporting_currency: str = "USD",
) -> Report:
    """Computes Historical VaR, Parametric VaR, Euler Component VaR, PCA, and VaR backtests."""
    return Report(
        _call_rust(
            _analyze_book_var_report_py,
            book._inner,
            market._inner,
            _to_json_text(spec or {}),
            reporting_currency,
        )
    )


def analyze_credit_event_report(spec: Any) -> Report:
    """Evaluates ISDA credit-event auction settlement and idempotent event ledger handling."""
    return Report(_call_rust(_analyze_credit_event_report_py, _to_json_text(spec)))


def analyze_base_correlation_report(spec: Any) -> Report:
    """Calibrates a 1-factor Gaussian copula synthetic tranche base-correlation curve."""
    return Report(_call_rust(_analyze_base_correlation_report_py, _to_json_text(spec)))


def compare_pricing_engines_report(spec: Any | None = None) -> Report:
    """Compares shared numerical pricing engines (COS, Carr-Madan, Tree, PDE, MC, or Commodity 2F)."""
    return Report(_call_rust(_compare_pricing_engines_report_py, _to_json_text(spec or {})))


def analyze_xva_report(
    book: Book,
    market: Market,
    spec: Any | None = None,
    *,
    reporting_currency: str = "USD",
) -> Report:
    """Simulates forward-measure exposure profiles and computes bilateral CVA/DVA/FVA and WWR CVA."""
    return Report(
        _call_rust(
            _analyze_xva_report_py,
            book._inner,
            market._inner,
            _to_json_text(spec or {}),
            reporting_currency,
        )
    )


def analyze_regulatory_capital_report(
    book: Book,
    market: Market,
    spec: Any | None = None,
    *,
    reporting_currency: str = "USD",
) -> Report:
    """Computes Basel SA-CCR EAD, ISDA SIMM margin, and Basel FRTB SBM capital on `book`."""
    return Report(
        _call_rust(
            _analyze_regulatory_capital_report_py,
            book._inner,
            market._inner,
            _to_json_text(spec or {}),
            reporting_currency,
        )
    )


def analyze_qis_and_hedging_report(spec: Any | None = None) -> Report:
    """Evaluates causal Volatility-Target QIS indices, static replication, or dynamic hedging."""
    return Report(_call_rust(_analyze_qis_and_hedging_report_py, _to_json_text(spec or {})))


__all__ = [
    "Book",
    "BookValuationOutcome",
    "ExplainOutcome",
    "Market",
    "Quotes",
    "Report",
    "RiskOutcome",
    "Trade",
    "ValidationError",
    "ValuationOutcome",
    "__version__",
    "analyze_base_correlation_report",
    "analyze_book_var_report",
    "analyze_credit_event_report",
    "analyze_qis_and_hedging_report",
    "analyze_regulatory_capital_report",
    "analyze_sabr_smile_report",
    "analyze_xva_report",
    "calibrate_sofr",
    "compare_pricing_engines_report",
    "compute_hull_white_wwr_cva_json",
    "compute_simm",
    "compute_simm_public_json",
    "compute_wwr_cva",
    "covered_interest_forward",
    "datasets",
    "date_add_days",
    "discount_factor",
    "expand_structured_payoff_json",
    "inspect_schedule_report",
    "price_structured_template",
    "price_structured_template_json",
    "run_book_scenarios_report",
    "set_show_handler",
    "snapshot_hash",
    "types",
    "validate_payoff_dsl",
    "validate_trade_import",
    "validate_trade_import_json",
    "version",
]
