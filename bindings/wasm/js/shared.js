// Shared JavaScript facade over wasm-bindgen bindings (`ADR-0021`).
// Zero financial mathematics lives here: all validation, calibration, pricing, and risk execute in Rust.
import * as raw from './tenorquant.js';

let customShowHandler = null;
let defaultHostShow = null;

export function configureDefaultShow(fn) {
  defaultHostShow = fn;
}

export function setShowHandler(handler) {
  customShowHandler = handler ?? null;
  raw.set_show_handler(handler ?? undefined);
}

function dispatchShow(html, target) {
  if (typeof customShowHandler === 'function') {
    customShowHandler(html, target);
    return true;
  }
  if (typeof defaultHostShow === 'function') {
    return defaultHostShow(html, target);
  }
  return false;
}

function toJsonString(value) {
  return typeof value === 'string' ? value : JSON.stringify(value);
}

function attachOutcomeMethods(outcome) {
  if (outcome && typeof outcome === 'object' && typeof outcome.reportText === 'string') {
    Object.defineProperties(outcome, {
      toString: {
        value() {
          return outcome.reportText;
        },
        enumerable: false,
      },
      show: {
        value(target) {
          return dispatchShow(outcome.reportHtml, target);
        },
        enumerable: false,
      },
    });
  }
  return outcome;
}

function makeEnvelope(tradeId, payload, opts = {}) {
  const env = {
    schema_version: 1,
    trade_id: tradeId,
    quantity: opts.quantity ?? 1.0,
    metadata: {
      desk: opts.desk ?? null,
      strategy: opts.strategy ?? null,
      counterparty: opts.counterparty ?? null,
      csa: opts.csa ?? null,
    },
    payload,
  };
  if (opts.conversion_pair ?? opts.conversionPair) {
    env.conversion_pair = opts.conversion_pair ?? opts.conversionPair;
  }
  const policy = opts.valuation_policy ?? opts.valuationPolicy;
  if (policy) {
    env.valuation_policy = policy;
  }
  const overrides = opts.convention_overrides ?? opts.conventionOverrides;
  if (overrides) {
    env.convention_overrides = overrides;
  }
  return env;
}

let patched = false;

export function installFacade() {
  if (patched) return;
  patched = true;

  const { Quotes, Market, Trade, Book, Report } = raw;

  for (const Cls of [Quotes, Market, Trade, Book, Report]) {
    if (typeof Symbol.dispose === 'symbol' && Cls?.prototype && !Cls.prototype[Symbol.dispose]) {
      Cls.prototype[Symbol.dispose] = function dispose() {
        this.free();
      };
    }
  }

  Report.prototype.toString = function toString() {
    return this.toText();
  };
  const rawReportShow = Report.prototype.show;
  Report.prototype.show = function show(target) {
    if (typeof customShowHandler === 'function') {
      return rawReportShow.call(this);
    }
    return dispatchShow(this.toHtml(), target);
  };

  const rawFromPairs = Quotes.fromPairsJson.bind(Quotes);
  Quotes.fromPairs = function fromPairs(asOf, pairs) {
    return rawFromPairs(asOf, toJsonString(pairs));
  };

  const rawCalibrate = Market.calibrate.bind(Market);
  Market.calibrate = function calibrate(quotes, specOrStages) {
    if (typeof specOrStages === 'string') {
      return rawCalibrate(quotes, specOrStages);
    }
    const normalized = Array.isArray(specOrStages)
      ? { schema_version: 1, allow_provisional: false, stages: specOrStages }
      : {
          schema_version: specOrStages?.schema_version ?? 1,
          allow_provisional: specOrStages?.allow_provisional ?? specOrStages?.allowProvisional ?? false,
          stages: specOrStages?.stages ?? [],
        };
    return rawCalibrate(quotes, JSON.stringify(normalized));
  };

  const rawTradeFromJson = Trade.fromJson.bind(Trade);
  Trade.fromJson = function fromJson(payload) {
    return rawTradeFromJson(toJsonString(payload));
  };

  const rawTradeStructured = Trade.structured.bind(Trade);
  Trade.structured = function structured(template, models = []) {
    return rawTradeStructured(toJsonString(template), toJsonString(models));
  };

  Trade.ois = function ois(tradeId, convention, tenor, opts = {}) {
    const payload = {
      type: 'ois',
      convention,
      tenor,
      notional: opts.notional,
      pay_fixed: opts.pay_fixed ?? opts.payFixed ?? true,
    };
    const rate = opts.fixed_rate ?? opts.fixedRate;
    if (rate !== undefined && rate !== null) payload.fixed_rate = rate;
    const td = opts.trade_date ?? opts.tradeDate;
    if (td) payload.trade_date = td;
    const cp = opts.clearing_profile ?? opts.clearingProfile;
    if (cp) payload.clearing_profile = cp;
    return Trade.fromJson(makeEnvelope(tradeId, payload, opts));
  };

  Trade.fxForward = function fxForward(tradeId, pair, settlementOrTenor, opts = {}) {
    const payload = {
      type: 'fx_forward',
      pair,
      settlement_or_tenor: settlementOrTenor,
      base_notional: opts.base_notional ?? opts.baseNotional,
    };
    const fwd = opts.fixed_forward ?? opts.fixedForward;
    if (fwd !== undefined && fwd !== null) payload.fixed_forward = fwd;
    const td = opts.trade_date ?? opts.tradeDate;
    if (td) payload.trade_date = td;
    return Trade.fromJson(makeEnvelope(tradeId, payload, opts));
  };

  Trade.rfrXcs = function rfrXcs(tradeId, baseOisConvention, quoteOisConvention, tenor, opts = {}) {
    const payload = {
      type: 'cross_currency_swap',
      base_ois_convention: baseOisConvention,
      quote_ois_convention: quoteOisConvention,
      tenor,
      base_notional: opts.base_notional ?? opts.baseNotional,
      pay_base: opts.pay_base ?? opts.payBase ?? true,
      clearing_profile: opts.clearing_profile ?? opts.clearingProfile ?? 'INTERDEALER.RFR.XCS.2D',
    };
    const spread = opts.base_spread ?? opts.baseSpread;
    if (spread !== undefined && spread !== null) payload.base_spread = spread;
    const fx0 = opts.initial_fx_rate ?? opts.initialFxRate;
    if (fx0 !== undefined && fx0 !== null) payload.initial_fx_rate = fx0;
    const td = opts.trade_date ?? opts.tradeDate;
    if (td) payload.trade_date = td;
    return Trade.fromJson(makeEnvelope(tradeId, payload, opts));
  };

  Trade.cds = function cds(tradeId, creditId, maturityOrTenor, opts = {}) {
    const payload = {
      type: 'standard_cds',
      credit_id: creditId,
      maturity_or_tenor: maturityOrTenor,
      notional: opts.notional,
      coupon: opts.coupon ?? 0.01,
      recovery_rate: opts.recovery_rate ?? opts.recoveryRate ?? 0.4,
      protection_buyer: opts.protection_buyer ?? opts.protectionBuyer ?? true,
    };
    const td = opts.trade_date ?? opts.tradeDate;
    if (td) payload.trade_date = td;
    return Trade.fromJson(makeEnvelope(tradeId, payload, opts));
  };

  Trade.swaption = function swaption(tradeId, convention, expiryTenor, swapTenor, opts = {}) {
    const payload = {
      type: 'swaption',
      convention,
      expiry_tenor: expiryTenor,
      swap_tenor: swapTenor,
      notional: opts.notional,
      payer: opts.payer ?? true,
      long: opts.long ?? true,
      settlement: opts.settlement ?? 'physical',
    };
    if (opts.strike !== undefined && opts.strike !== null) payload.strike = opts.strike;
    const td = opts.trade_date ?? opts.tradeDate;
    if (td) payload.trade_date = td;
    return Trade.fromJson(makeEnvelope(tradeId, payload, opts));
  };

  Trade.fxOption = function fxOption(tradeId, pair, expiryOrTenor, opts = {}) {
    const payload = {
      type: 'fx_option',
      pair,
      expiry_or_tenor: expiryOrTenor,
      strike: opts.strike,
      base_notional: opts.base_notional ?? opts.baseNotional,
      call: opts.call ?? true,
    };
    const sc = opts.settlement_currency ?? opts.settlementCurrency;
    if (sc) payload.settlement_currency = sc;
    if (opts.volatility !== undefined && opts.volatility !== null) payload.volatility = opts.volatility;
    const td = opts.trade_date ?? opts.tradeDate;
    if (td) payload.trade_date = td;
    return Trade.fromJson(makeEnvelope(tradeId, payload, opts));
  };

  Trade.indexOption = function indexOption(tradeId, contractId, expiryOrMonth, opts = {}) {
    const payload = {
      type: 'index_option',
      contract_id: contractId,
      expiry_or_month: expiryOrMonth,
      strike: opts.strike,
      call: opts.call ?? true,
      contracts: opts.contracts ?? 1.0,
      long: opts.long ?? true,
    };
    if (opts.volatility !== undefined && opts.volatility !== null) payload.volatility = opts.volatility;
    const td = opts.trade_date ?? opts.tradeDate;
    if (td) payload.trade_date = td;
    return Trade.fromJson(makeEnvelope(tradeId, payload, opts));
  };

  Trade.fromPayload = function fromPayload(tradeId, payload, opts = {}) {
    return Trade.fromJson(makeEnvelope(tradeId, payload, opts));
  };

  Trade.prototype.withPolicy = function withPolicy(valuationPolicy, conventionOverrides = null) {
    const env = JSON.parse(this.toJson());
    env.valuation_policy = valuationPolicy;
    if (conventionOverrides) {
      env.convention_overrides = conventionOverrides;
    }
    return Trade.fromJson(env);
  };

  const rawTradeValuation = Trade.prototype.valuation;
  Trade.prototype.valuation = function valuation(market) {
    return attachOutcomeMethods(rawTradeValuation.call(this, market));
  };

  const rawTradeRisk = Trade.prototype.risk;
  Trade.prototype.risk = function risk(market, optsOrGamma = false) {
    const gamma = typeof optsOrGamma === 'boolean' ? optsOrGamma : Boolean(optsOrGamma?.gamma);
    return attachOutcomeMethods(rawTradeRisk.call(this, market, gamma));
  };

  const rawBookFromJson = Book.fromJson.bind(Book);
  Book.fromJson = function fromJson(payload) {
    return rawBookFromJson(toJsonString(payload));
  };

  Book.fromTrades = function fromTrades(trades) {
    const envelopes = Array.from(trades, (t) => JSON.parse(t.toJson()));
    return Book.fromJson({ schema_version: 1, trades: envelopes });
  };

  const rawBookValuation = Book.prototype.valuation;
  Book.prototype.valuation = function valuation(market, reportingCurrency = 'USD') {
    const ccy =
      typeof reportingCurrency === 'string'
        ? reportingCurrency
        : (reportingCurrency?.reportingCurrency ?? reportingCurrency?.reporting_currency ?? 'USD');
    return attachOutcomeMethods(rawBookValuation.call(this, market, ccy));
  };

  const rawBookRisk = Book.prototype.risk;
  Book.prototype.risk = function risk(market, ccyOrOpts = 'USD', maybeGamma = false) {
    if (typeof ccyOrOpts === 'object' && ccyOrOpts !== null) {
      const ccy = ccyOrOpts.reportingCurrency ?? ccyOrOpts.reporting_currency ?? 'USD';
      const gamma = Boolean(ccyOrOpts.gamma);
      return attachOutcomeMethods(rawBookRisk.call(this, market, ccy, gamma));
    }
    return attachOutcomeMethods(rawBookRisk.call(this, market, ccyOrOpts, Boolean(maybeGamma)));
  };

  const rawBookExplain = Book.prototype.explain;
  Book.prototype.explain = function explain(prevMarket, currMarket, ccyOrOpts = 'USD', maybeSecondOrder = false) {
    if (typeof ccyOrOpts === 'object' && ccyOrOpts !== null) {
      const ccy = ccyOrOpts.reportingCurrency ?? ccyOrOpts.reporting_currency ?? 'USD';
      const second = Boolean(ccyOrOpts.secondOrder ?? ccyOrOpts.second_order);
      return attachOutcomeMethods(rawBookExplain.call(this, prevMarket, currMarket, ccy, second));
    }
    return attachOutcomeMethods(
      rawBookExplain.call(this, prevMarket, currMarket, ccyOrOpts, Boolean(maybeSecondOrder)),
    );
  };

  const rawBookTheta = Book.prototype.theta;
  Book.prototype.theta = function theta(market, targetDate, reportingCurrency = 'USD') {
    const ccy =
      typeof reportingCurrency === 'string'
        ? reportingCurrency
        : (reportingCurrency?.reportingCurrency ?? reportingCurrency?.reporting_currency ?? 'USD');
    return rawBookTheta.call(this, market, targetDate, ccy);
  };

  const rawParametricVar = Book.prototype.parametricVar;
  Book.prototype.parametricVar = function parametricVar(meanPnl, variancePnl, confidence = 0.99) {
    return rawParametricVar.call(this, meanPnl, variancePnl, confidence);
  };

  Book.prototype.scenarios = function scenarios(market, scenariosSpec, reportingCurrency = 'USD') {
    return runBookScenariosReport(this, market, scenariosSpec, reportingCurrency);
  };

  Book.prototype.report = function report(market, nextOrOpts = null, maybeCcy = 'USD') {
    if (nextOrOpts && typeof nextOrOpts.asOfDate === 'function') {
      const ccy =
        typeof maybeCcy === 'string'
          ? maybeCcy
          : (maybeCcy?.reportingCurrency ?? maybeCcy?.reporting_currency ?? 'USD');
      return this.reportEod(market, nextOrOpts, ccy);
    }
    if (nextOrOpts && typeof nextOrOpts === 'object') {
      const nxt = nextOrOpts.nextMarket ?? nextOrOpts.next_market ?? null;
      const ccy = nextOrOpts.reportingCurrency ?? nextOrOpts.reporting_currency ?? 'USD';
      if (nxt) {
        return this.reportEod(market, nxt, ccy);
      }
      return this.reportSingle(market, ccy);
    }
    const ccy = typeof nextOrOpts === 'string' ? nextOrOpts : maybeCcy;
    return this.reportSingle(market, ccy);
  };
}

export const datasets = {
  file: (name) => raw.dataset_file(name),
  deskQuotes: () => raw.dataset_desk_quotes(),
  deskNextQuotes: () => raw.dataset_desk_next_quotes(),
  calibrateDeskMarket: (quotes) => raw.dataset_calibrate_desk_market(quotes),
  deskBook: () => raw.dataset_desk_book(),
  usdRatesQuotes: () => raw.dataset_usd_rates_quotes(),
  g10CrossCurrencyQuotes: () => raw.dataset_g10_cross_currency_quotes(),
  g10CrossCurrencyNextQuotes: () => raw.dataset_g10_cross_currency_next_quotes(),
  calibrateG10Market: (quotes) => raw.dataset_calibrate_g10_market(quotes),
  sampleBook: () => raw.dataset_sample_book(),
  equityAndSingleStockQuotes: () => raw.dataset_equity_and_single_stock_quotes(),
  hybridCrossAssetQuotes: () => raw.dataset_hybrid_cross_asset_quotes(),
};

export function validatePayoffDsl(script) {
  return JSON.parse(raw.validate_payoff_dsl(script));
}

export function computeSimm(crif) {
  return raw.compute_simm_public_json(toJsonString(crif));
}

export function computeWwrCva(spec) {
  return JSON.parse(raw.compute_hull_white_wwr_cva_json(toJsonString(spec)));
}

export function validateTradeImport(formatName, payload) {
  return JSON.parse(raw.validate_trade_import_json(formatName, toJsonString(payload)));
}

export function priceStructuredTemplate(template, models, market) {
  return raw.price_structured_template_json(toJsonString(template), toJsonString(models), market);
}

export function inspectScheduleReport(spec) {
  return raw.inspect_schedule_report_wasm(toJsonString(spec));
}

export function analyzeSabrSmileReport(spec) {
  return raw.analyze_sabr_smile_report_wasm(toJsonString(spec));
}

export function runBookScenariosReport(book, market, scenarios, reportingCurrency = 'USD') {
  const ccy =
    typeof reportingCurrency === 'string'
      ? reportingCurrency
      : (reportingCurrency?.reportingCurrency ?? reportingCurrency?.reporting_currency ?? 'USD');
  return raw.run_book_scenarios_report_wasm(book, market, toJsonString(scenarios), ccy);
}

export function analyzeBookVarReport(book, market, spec = {}, reportingCurrency = 'USD') {
  const ccy =
    typeof reportingCurrency === 'string'
      ? reportingCurrency
      : (reportingCurrency?.reportingCurrency ?? reportingCurrency?.reporting_currency ?? 'USD');
  return raw.analyze_book_var_report_wasm(book, market, toJsonString(spec ?? {}), ccy);
}

export function analyzeCreditEventReport(spec) {
  return raw.analyze_credit_event_report_wasm(toJsonString(spec));
}

export function analyzeBaseCorrelationReport(spec) {
  return raw.analyze_base_correlation_report_wasm(toJsonString(spec));
}

export function comparePricingEnginesReport(spec = {}) {
  return raw.compare_pricing_engines_report_wasm(toJsonString(spec ?? {}));
}

export function analyzeXvaReport(book, market, spec = {}, reportingCurrency = 'USD') {
  const ccy =
    typeof reportingCurrency === 'string'
      ? reportingCurrency
      : (reportingCurrency?.reportingCurrency ?? reportingCurrency?.reporting_currency ?? 'USD');
  return raw.analyze_xva_report_wasm(book, market, toJsonString(spec ?? {}), ccy);
}

export function analyzeRegulatoryCapitalReport(book, market, spec = {}, reportingCurrency = 'USD') {
  const ccy =
    typeof reportingCurrency === 'string'
      ? reportingCurrency
      : (reportingCurrency?.reportingCurrency ?? reportingCurrency?.reporting_currency ?? 'USD');
  return raw.analyze_regulatory_capital_report_wasm(book, market, toJsonString(spec ?? {}), ccy);
}

export function analyzeQisAndHedgingReport(spec = {}) {
  return raw.analyze_qis_and_hedging_report_wasm(toJsonString(spec ?? {}));
}
