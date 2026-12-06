import assert from 'node:assert/strict';
import test from 'node:test';

import {
  Book,
  Market,
  Quotes,
  Trade,
  computeSimm,
  computeWwrCva,
  datasets,
  setShowHandler,
  validatePayoffDsl,
  validateTradeImport,
} from '../pkg/node.js';

test('Node auto-init facade and JavaScript README workflows execute end-to-end', () => {
  const captured = [];
  setShowHandler((html) => {
    captured.push(html);
  });
  try {
    // 1. Calibration
    const quotes = datasets.g10CrossCurrencyQuotes();
    const market = Market.calibrate(quotes, {
      stages: [
        { type: 'rate_curve', convention: 'USD.SOFR.OIS', tenors: ['1Y', '2Y', '5Y'] },
        { type: 'rate_curve', convention: 'EUR.ESTR.OIS', tenors: ['1Y', '2Y', '5Y'] },
        { type: 'rate_curve', convention: 'GBP.SONIA.OIS', tenors: ['1Y', '2Y', '5Y'] },
        { type: 'fx_spot', pair: 'EURUSD' },
        { type: 'fx_spot', pair: 'GBPUSD' },
        {
          type: 'xcs_curve',
          base_ois_convention: 'GBP.SONIA.OIS',
          quote_ois_convention: 'USD.SOFR.OIS',
          tenors: ['1Y', '2Y', '5Y'],
        },
        {
          type: 'cds_curve',
          credit_id: 'ACME.SNRFOR.USD.XR14',
          terms: ['1Y', '3Y', '5Y'],
          running_coupon: 0.01,
          recovery_rate: 0.4,
        },
      ],
    });
    const dfs = market.discountFactorsBatch('USD', '2027-11-20,2028-11-20,2031-11-20');
    assert.ok(dfs instanceof Float64Array && dfs.length === 3);
    assert.equal(market.report().show(), true);

    // 2. Book, Greeks & P&L explain
    const nextQuotes = datasets.g10CrossCurrencyNextQuotes();
    const nextMarket = datasets.calibrateG10Market(nextQuotes);
    const trades = [
      Trade.ois('USD-OIS-5Y', 'USD.SOFR.OIS', '5Y', {
        tradeDate: '2026-11-20',
        notional: 10_000_000,
        fixedRate: 0.039,
        payFixed: true,
        desk: 'RATES',
      }),
      Trade.fxForward('EURUSD-FWD-6M', 'EURUSD', '6M', {
        tradeDate: '2026-11-20',
        baseNotional: 3_000_000,
        fixedForward: 1.092,
        desk: 'FX',
      }),
      Trade.rfrXcs('GBPUSD-XCS-2Y', 'GBP.SONIA.OIS', 'USD.SOFR.OIS', '2Y', {
        tradeDate: '2026-11-20',
        baseNotional: 4_000_000,
        initialFxRate: 1.262,
        baseSpread: -0.0009,
        payBase: false,
        desk: 'FX',
      }),
      Trade.cds('ACME-CDS-5Y', 'ACME.SNRFOR.USD.XR14', '2031-12-20', {
        tradeDate: '2026-11-20',
        notional: 5_000_000,
        coupon: 0.01,
        protectionBuyer: true,
        desk: 'CREDIT',
      }),
    ];
    const book = Book.fromTrades(trades);
    const valuation = book.valuation(market, 'USD');
    const risk = book.risk(market, { reportingCurrency: 'USD', gamma: true });
    const explain = book.explain(market, nextMarket, { reportingCurrency: 'USD', secondOrder: true });

    assert.match(`${valuation}`, /Book Valuation Report/);
    assert.ok(risk.delta instanceof Float64Array && risk.gamma instanceof Float64Array);
    valuation.show();
    risk.show();
    explain.show();

    // 3. Structured payoffs & hybrids
    const payoff = validatePayoffDsl(`
      payoff "QUANTO_NKY_CALL" currency USD collateral USD {
        event 2027-11-19 {
          let s = observe("QUANTO.NKY.USD", 2027-11-19);
          pay max(s - 38000.0, 0.0) * 10.0 USD on 2027-11-22;
        }
      }
    `);
    assert.equal(payoff.name, 'QUANTO_NKY_CALL');

    const hybQuotes = datasets.hybridCrossAssetQuotes();
    const hybMarket = Market.calibrate(hybQuotes, {
      allowProvisional: true,
      stages: [
        { type: 'rate_curve', convention: 'USD.SOFR.OIS', tenors: ['1Y', '2Y', '5Y'] },
        { type: 'rate_curve', convention: 'EUR.ESTR.OIS', tenors: ['1Y', '2Y', '5Y'] },
        { type: 'rate_curve', convention: 'JPY.TONA.OIS', tenors: ['1Y', '2Y', '5Y'] },
        { type: 'fx_spot', pair: 'EURUSD' },
        { type: 'fx_spot', pair: 'USDJPY' },
        { type: 'equity_spot', index: 'AAPL' },
        {
          type: 'cds_curve',
          credit_id: 'ACME.SNRFOR.USD.XR14',
          terms: ['1Y', '3Y', '5Y'],
          running_coupon: 0.01,
          recovery_rate: 0.4,
        },
      ],
    });
    const prdc = Trade.structured(
      {
        schema_version: 1,
        trade_id: 'USDJPY-PRDC-3Y',
        product_category: 'prdc',
        setup: {
          schema_version: 1,
          name: 'desk-hybrids',
          category_assignments: {
            prdc: {
              model_id: 'HYB.USDJPY.2CHW',
              engine: {
                engine: 'monte_carlo',
                paths: 256,
                seed: 42,
                quasi_random: false,
                antithetic: true,
                brownian_bridge: false,
              },
            },
          },
          trade_overrides: {},
        },
        spec: {
          type: 'callable_prdc',
          pair: 'USDJPY',
          notional: 100_000_000,
          initial_fx: 150.0,
          foreign_gearing: 0.08,
          domestic_deduction: 0.04,
          coupon_cap: 0.1,
          coupon_dates: ['2027-11-22', '2028-11-20', '2029-11-20'],
          accruals: [1.0, 1.0, 1.0],
          callable_from_index: 1,
        },
      },
      [
        {
          schema_version: 1,
          id: 'HYB.USDJPY.2CHW',
          spec: {
            type: 'two_currency_rates_fx',
            pair: 'USDJPY',
            a_dom: 0.03,
            sigma_dom: 0.007,
            a_for: 0.05,
            sigma_for: 0.01,
            sigma_fx: 0.11,
            rho_df: 0.25,
            rho_dx: -0.3,
            rho_fx: -0.2,
          },
        },
      ],
    );
    prdc.valuation(hybMarket).show();

    // 4. SIMM, WWR CVA & CDM import
    const simmUsd = computeSimm({
      schema_version: 1,
      portfolio_id: 'NETTING.SET.01',
      calculation_currency: 'USD',
      records: [
        {
          trade_id: 'IRS-USD-5Y',
          risk_type: 'Risk_IRCurve',
          qualifier: 'USD',
          bucket: 'USD',
          label1: '5Y',
          label2: 'OIS',
          amount_usd: 4500,
        },
      ],
    });
    assert.ok(simmUsd > 0);
    const wwr = computeWwrCva({
      times: [1.0, 2.0],
      exposures: [
        [1.25, 1.8],
        [0.45, 0.7],
      ],
      discount_factors: [0.96, 0.92],
      market_survival_probabilities: [0.98, 0.96],
      lgd: 0.6,
      wwr_slope_b: 0.35,
    });
    assert.ok(wwr.cva > 0);
    const env = validateTradeImport('cdm', {
      tradeId: 'CDM-SOFR-5Y',
      payout: {
        payoutType: 'interestRateSwap',
        convention: 'USD.SOFR.OIS',
        tenor: '5Y',
        notional: 10_000_000,
        fixedRate: 0.04,
        payFixed: true,
      },
    });
    const imported = Trade.fromJson(env);
    assert.equal(imported.id(), 'CDM-SOFR-5Y');

    const pairQuotes = Quotes.fromPairs('2026-11-20', { 'USD.SOFR.OIS:1Y': 0.0425 });
    assert.equal(pairQuotes.len(), 1);

    // 5. Flagship CSV desk book & unified tearsheet report
    const deskQuotes = Quotes.fromCsv('2026-11-20', datasets.file('quotes.csv'));
    const deskNextQuotes = datasets.deskNextQuotes();
    const deskMarket = datasets.calibrateDeskMarket(deskQuotes);
    const deskNextMarket = datasets.calibrateDeskMarket(deskNextQuotes);
    const deskBook = Book.fromCsv(datasets.file('trades.csv'));
    assert.equal(deskBook.len(), 20);
    const unified = deskBook.report(deskMarket, deskNextMarket, 'USD');
    assert.match(unified.toHtml(), /Multi-Desk Derivatives Book/);
    unified.show();

    assert.equal(captured.length, 6);

    unified.free();
    deskBook.free();
    deskNextMarket.free();
    deskMarket.free();
    deskNextQuotes.free();
    deskQuotes.free();
    pairQuotes.free();
    imported.free();
    prdc.free();
    hybMarket.free();
    hybQuotes.free();
    for (const t of trades) t.free();
    book.free();
    nextMarket.free();
    nextQuotes.free();
    market.free();
    quotes.free();
  } finally {
    setShowHandler(null);
  }
});
