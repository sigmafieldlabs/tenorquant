// TenorQuant Web Worker & Node worker_threads execution host (`ADR-0021` / `AP01`).
// Runs all calibration, pricing, AD sensitivity, SIMM, and WWR CVA workloads off the main thread.

import init, {
  Book,
  Market,
  Quotes,
  analyze_book_risk_json,
  analyze_book_xva_and_capital_json,
  compute_hull_white_wwr_cva_json,
  compute_simm_public_json,
  dataset_calibrate_g10_market,
  dataset_g10_cross_currency_next_quotes,
  dataset_g10_cross_currency_quotes,
  dataset_sample_book,
  evaluate_pre_trade_json,
  explain_book_json,
  inspect_market_json,
  price_structured_template_json,
  price_trade_detailed_json,
  reference_catalogue_json,
  validate_payoff_dsl,
  validate_trade_import_json,
  version,
} from './tenorquant.js';

function toJsonString(value) {
  return typeof value === 'string' ? value : JSON.stringify(value);
}

function buildQuotes(input) {
  if (input && typeof input === 'object' && typeof input.snapshotJson === 'string') {
    return Quotes.fromSnapshotJson(input.snapshotJson);
  }
  if (input && typeof input === 'object' && typeof input.csv === 'string') {
    return Quotes.fromCsv(input.asOf, input.csv);
  }
  if (input && typeof input === 'object' && input.pairs !== undefined) {
    let pairs = input.pairs;
    if (Array.isArray(input.fixings) && input.fixings.length > 0) {
      const extra = input.fixings.map((f) => [`FIXING:${f.index}:${f.date}`, Number(f.value)]);
      pairs = Array.isArray(pairs)
        ? [...pairs, ...extra]
        : [...Object.entries(pairs), ...extra];
    }
    return Quotes.fromPairsJson(input.asOf, toJsonString(pairs));
  }
  return Quotes.fromSnapshotJson(toJsonString(input));
}

function dispatch(method, params = {}) {
  switch (method) {
    case 'version':
      return { value: version(), transfer: [] };

    case 'validatePayoffDsl':
      return { value: validate_payoff_dsl(params.script ?? ''), transfer: [] };

    case 'computeSimm':
      return { value: compute_simm_public_json(toJsonString(params.crif)), transfer: [] };

    case 'computeWwrCva':
      return {
        value: JSON.parse(compute_hull_white_wwr_cva_json(toJsonString(params.spec))),
        transfer: [],
      };

    case 'calibrateAndValueBook': {
      const quotes = buildQuotes(params.quotes);
      const market = Market.calibrate(quotes, toJsonString(params.marketSpec));
      const book = Book.fromJson(toJsonString(params.book));
      const out = book.valuation(market, params.reportingCurrency ?? 'USD');
      book.free();
      market.free();
      quotes.free();
      return { value: out, transfer: [] };
    }

    case 'calibrateAndRiskBook': {
      const quotes = buildQuotes(params.quotes);
      const market = Market.calibrate(quotes, toJsonString(params.marketSpec));
      const book = Book.fromJson(toJsonString(params.book));
      const out = book.risk(market, params.reportingCurrency ?? 'USD', Boolean(params.gamma));
      const transfer = [];
      if (out.delta instanceof Float64Array) {
        transfer.push(out.delta.buffer);
      }
      if (out.gamma instanceof Float64Array) {
        transfer.push(out.gamma.buffer);
      }
      book.free();
      market.free();
      quotes.free();
      return { value: out, transfer };
    }

    case 'priceStructuredTemplate': {
      const quotes = buildQuotes(params.quotes);
      const market = Market.calibrate(quotes, toJsonString(params.marketSpec));
      const pv = price_structured_template_json(
        toJsonString(params.template),
        toJsonString(params.models ?? []),
        market,
      );
      market.free();
      quotes.free();
      return { value: pv, transfer: [] };
    }

    case 'runSampleG10Explain': {
      const q0 = dataset_g10_cross_currency_quotes();
      const q1 = dataset_g10_cross_currency_next_quotes();
      const m0 = dataset_calibrate_g10_market(q0);
      const m1 = dataset_calibrate_g10_market(q1);
      const book = dataset_sample_book();
      const out = book.explain(m0, m1, params.reportingCurrency ?? 'USD', Boolean(params.secondOrder));
      book.free();
      m1.free();
      m0.free();
      q1.free();
      q0.free();
      return { value: out, transfer: [] };
    }

    case 'getReferenceCatalogue':
      return { value: JSON.parse(reference_catalogue_json()), transfer: [] };

    case 'importInteropTrade':
      return {
        value: JSON.parse(
          validate_trade_import_json(String(params.format ?? 'envelope'), toJsonString(params.payload)),
        ),
        transfer: [],
      };

    case 'inspectMarket': {
      const quotes = buildQuotes(params.quotes);
      let market;
      try {
        market = Market.calibrate(quotes, toJsonString(params.marketSpec));
        return { value: JSON.parse(inspect_market_json(market)), transfer: [] };
      } finally {
        market?.free();
        quotes.free();
      }
    }

    case 'priceTradeDetailed': {
      const quotes = buildQuotes(params.quotes);
      let market;
      try {
        market = Market.calibrate(quotes, toJsonString(params.marketSpec));
        const raw = price_trade_detailed_json(
          market,
          toJsonString(params.trade),
          toJsonString(params.options ?? {}),
        );
        return { value: JSON.parse(raw), transfer: [] };
      } finally {
        market?.free();
        quotes.free();
      }
    }

    case 'evaluatePreTrade': {
      const quotes = buildQuotes(params.quotes);
      try {
        const raw = evaluate_pre_trade_json(
          quotes,
          toJsonString(params.marketSpec),
          toJsonString(params.book),
          toJsonString(params.candidateTrade),
          toJsonString(params.options ?? {}),
        );
        return { value: JSON.parse(raw), transfer: [] };
      } finally {
        quotes.free();
      }
    }

    case 'explainBook': {
      const prevQuotes = buildQuotes(params.prevQuotes);
      const currQuotes = buildQuotes(params.currQuotes);
      try {
        const raw = explain_book_json(
          prevQuotes,
          currQuotes,
          toJsonString(params.marketSpec),
          toJsonString(params.book),
          toJsonString(params.options ?? {}),
        );
        return { value: JSON.parse(raw), transfer: [] };
      } finally {
        currQuotes.free();
        prevQuotes.free();
      }
    }

    case 'analyzeBookRisk': {
      const quotes = buildQuotes(params.quotes);
      try {
        const raw = analyze_book_risk_json(
          quotes,
          toJsonString(params.marketSpec),
          toJsonString(params.book),
          toJsonString(params.options ?? {}),
        );
        return { value: JSON.parse(raw), transfer: [] };
      } finally {
        quotes.free();
      }
    }

    case 'analyzeBookXvaAndCapital': {
      const quotes = buildQuotes(params.quotes);
      try {
        const raw = analyze_book_xva_and_capital_json(
          quotes,
          toJsonString(params.marketSpec),
          toJsonString(params.book),
          toJsonString(params.options ?? {}),
        );
        return { value: JSON.parse(raw), transfer: [] };
      } finally {
        quotes.free();
      }
    }

    default:
      throw new Error(`unknown worker method: ${String(method)}`);
  }
}

function handleRequest(msg, replyFn) {
  const id = msg?.id;
  try {
    const { value, transfer } = dispatch(msg?.method, msg?.params);
    replyFn({ id, ok: true, result: value }, transfer);
  } catch (err) {
    const issues = Array.isArray(err?.issues)
      ? err.issues.map((i) => ({ path: String(i.path), message: String(i.message) }))
      : undefined;
    replyFn(
      {
        id,
        ok: false,
        error: {
          name: err?.name ?? 'Error',
          message: err?.message ?? String(err),
          issues,
        },
      },
      [],
    );
  }
}

const isNode = typeof process !== 'undefined' && Boolean(process.versions?.node);

if (isNode) {
  const [{ parentPort }, { readFile }] = await Promise.all([
    import('node:worker_threads'),
    import('node:fs/promises'),
  ]);
  if (parentPort) {
    const wasmBytes = await readFile(new URL('./tenorquant_bg.wasm', import.meta.url));
    await init({ module_or_path: wasmBytes });
    parentPort.on('message', (msg) => {
      handleRequest(msg, (payload, transfer) => parentPort.postMessage(payload, transfer));
    });
  }
} else if (typeof self !== 'undefined') {
  const ready = init();
  self.onmessage = async (event) => {
    await ready;
    handleRequest(event.data, (payload, transfer) => self.postMessage(payload, transfer));
  };
}
