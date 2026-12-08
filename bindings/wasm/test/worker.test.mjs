import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';

import init, {
  Book,
  Market,
  Quotes,
  Trade,
  compute_hull_white_wwr_cva_json,
  dataset_calibrate_g10_market,
  dataset_g10_cross_currency_quotes,
  dataset_sample_book,
  set_show_handler,
} from '../pkg/tenorquant.js';
import { TenorQuantWorkerClient, ValidationError } from '../pkg/client.js';

const wasmBytes = await readFile(new URL('../pkg/tenorquant_bg.wasm', import.meta.url));
await init({ module_or_path: wasmBytes });

test('front-door WASM classes, Float64Array risk, show_handler, and multi-issue ValidationError work', () => {
  // 1. Multi-issue ValidationError carries `.issues` with indexed paths
  assert.throws(
    () => Quotes.fromCsv('2026-11-20', 'instrument,value\n,not_a_number\nBAD:KEY,NaN\n'),
    (err) => {
      assert.equal(err.name, 'ValidationError');
      assert.ok(Array.isArray(err.issues) && err.issues.length >= 2);
      assert.match(err.issues[0].path, /rows\[/);
      return true;
    },
  );

  // 2. G10 dataset -> Market -> Book valuation, Float64Array delta/gamma, and 80-col/HTML Report
  const quotes = dataset_g10_cross_currency_quotes();
  const market = dataset_calibrate_g10_market(quotes);
  const dfs = market.discountFactorsBatch('USD', '2027-11-20,2028-11-20,2031-11-20');
  assert.ok(dfs instanceof Float64Array && dfs.length === 3);
  assert.ok(dfs[0] > dfs[1] && dfs[1] > dfs[2]);

  let capturedHtml = '';
  set_show_handler((html) => {
    capturedHtml = html;
  });
  const mktReport = market.report();
  for (const line of mktReport.toText().split('\n')) {
    assert.ok(line.length <= 80, `exceeded 80 columns: ${line}`);
  }
  assert.equal(mktReport.show(), true);
  assert.match(capturedHtml, /<svg /);
  set_show_handler(undefined);

  const book = dataset_sample_book();
  const risk = book.risk(market, 'USD', true);
  assert.ok(risk.delta instanceof Float64Array && risk.delta.length > 5);
  assert.ok(risk.gamma instanceof Float64Array && risk.gamma.length === risk.delta.length ** 2);

  // 3. Single trade JSON roundtrip + WWR CVA
  const trade = Trade.fromJson(
    JSON.stringify({
      schema_version: 1,
      trade_id: 'OIS-JS-1',
      quantity: 1.0,
      payload: {
        type: 'ois',
        convention: 'USD.SOFR.OIS',
        tenor: '2Y',
        notional: 5_000_000,
        fixed_rate: 0.041,
        pay_fixed: true,
      },
    }),
  );
  const trdVal = trade.valuation(market);
  assert.ok(Number.isFinite(trdVal.pv));
  assert.match(trade.toJson(), /"type": "ois"/);

  const wwr = JSON.parse(
    compute_hull_white_wwr_cva_json(
      JSON.stringify({
        times: [1.0, 2.0],
        exposures: [
          [1.2, 1.8],
          [0.3, 0.5],
        ],
        discount_factors: [0.96, 0.92],
        market_survival_probabilities: [0.98, 0.96],
        lgd: 0.6,
        wwr_slope_b: 0.3,
      }),
    ),
  );
  assert.ok(wwr.cva > 0.0);

  trade.free();
  book.free();
  market.free();
  quotes.free();
});

test('TenorQuantWorkerClient runs end-to-end calculations and propagates ValidationError issues', async () => {
  const client = await TenorQuantWorkerClient.create();
  try {
    assert.equal(await client.version(), '0.1.1');

    const marketSpec = {
      schema_version: 1,
      allow_provisional: false,
      stages: [
        { type: 'rate_curve', convention: 'USD.SOFR.OIS', tenors: ['1Y', '2Y', '5Y'] },
      ],
    };
    const bookEnv = {
      schema_version: 1,
      trades: [
        {
          schema_version: 1,
          trade_id: 'WORKER-OIS-5Y',
          quantity: 1.0,
          payload: {
            type: 'ois',
            convention: 'USD.SOFR.OIS',
            tenor: '5Y',
            notional: 10_000_000,
            fixed_rate: 0.04,
            pay_fixed: true,
          },
        },
      ],
    };
    const quotesInput = {
      asOf: '2026-11-20',
      pairs: {
        'USD.SOFR.OIS:1Y': 0.0425,
        'USD.SOFR.OIS:2Y': 0.041,
        'USD.SOFR.OIS:5Y': 0.0395,
      },
    };

    const risk = await client.calibrateAndRiskBook({
      quotes: quotesInput,
      marketSpec,
      book: bookEnv,
      reportingCurrency: 'USD',
      gamma: true,
    });
    assert.ok(risk.delta instanceof Float64Array && risk.delta.length === 3);
    assert.ok(risk.gamma instanceof Float64Array && risk.gamma.length === 9);
    assert.match(risk.reportHtml, /<!DOCTYPE html>/);

    const explain = await client.runSampleG10Explain({ reportingCurrency: 'USD', secondOrder: true });
    assert.ok(Number.isFinite(explain.totalPnl));

    // Workstation D0 rich RPCs: catalogue, inspectMarket, priceTradeDetailed, evaluatePreTrade, explainBook, analyzeBookRisk, analyzeBookXvaAndCapital
    const cat = await client.getReferenceCatalogue();
    assert.ok(Array.isArray(cat.observables) && cat.observables.length > 20);

    const imported = await client.importInteropTrade('cdm', {
      tradeId: 'CDM-WORKER-1',
      payout: {
        payoutType: 'interestRateSwap',
        convention: 'USD.SOFR.OIS',
        tenor: '2Y',
        notional: 5_000_000,
        fixedRate: 0.04,
        payFixed: true,
      },
    });
    assert.equal(imported.trade_id, 'CDM-WORKER-1');

    const inspected = await client.inspectMarket({ quotes: quotesInput, marketSpec });
    assert.ok(Array.isArray(inspected.rate_curves) && inspected.rate_curves.length === 1);

    const detailed = await client.priceTradeDetailed({
      quotes: quotesInput,
      marketSpec,
      trade: bookEnv.trades[0],
    });
    assert.ok(Number.isFinite(detailed.pv));
    assert.ok(Array.isArray(detailed.schedule) && detailed.schedule.length > 0);
    assert.ok(detailed.scenario_ladder && Array.isArray(detailed.scenario_ladder.pvs));

    const pre = await client.evaluatePreTrade({
      quotes: quotesInput,
      marketSpec,
      book: bookEnv,
      candidateTrade: imported,
    });
    assert.ok(Array.isArray(pre.hedge_ticket.orders));

    const expDetailed = await client.explainBook({
      prevQuotes: quotesInput,
      currQuotes: {
        asOf: '2026-11-23',
        pairs: {
          'USD.SOFR.OIS:1Y': 0.043,
          'USD.SOFR.OIS:2Y': 0.0415,
          'USD.SOFR.OIS:5Y': 0.04,
        },
        fixings: [{ index: 'USD-SOFR', date: '2026-11-20', value: 0.042 }],
      },
      marketSpec,
      book: bookEnv,
    });
    assert.ok(Number.isFinite(expDetailed.total_pnl));
    assert.ok(Array.isArray(expDetailed.waterfall));

    const rsk = await client.analyzeBookRisk({
      quotes: quotesInput,
      marketSpec,
      book: bookEnv,
    });
    assert.ok(rsk.var.historical_99.var >= 0);

    const xva = await client.analyzeBookXvaAndCapital({
      quotes: quotesInput,
      marketSpec,
      book: bookEnv,
    });
    assert.ok(xva.saccr.total_ead > 0);
    assert.ok(Array.isArray(xva.wwr.sweep) && xva.wwr.sweep.length >= 5);

    await assert.rejects(
      () =>
        client.calibrateAndValueBook({
          quotes: { asOf: '2026-11-20', csv: 'instrument,value\n,NaN\nBAD,inf\n' },
          marketSpec,
          book: bookEnv,
        }),
      (err) => {
        assert.ok(err instanceof ValidationError);
        assert.ok(Array.isArray(err.issues) && err.issues.length >= 2);
        return true;
      },
    );
  } finally {
    await client.terminate();
  }
});
