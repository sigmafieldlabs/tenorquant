import init, {
  Book,
  Market,
  Quotes,
  Trade,
  compute_hull_white_wwr_cva_json,
  compute_simm_public_json,
  covered_interest_forward,
  dataset_g10_cross_currency_quotes,
  datasets,
  date_add_days,
  discount_factor,
  expand_structured_payoff_json,
  setShowHandler,
  set_show_handler,
  snapshot_hash,
  validatePayoffDsl,
  validate_payoff_dsl,
  validate_trade_import_json,
  version,
} from '../pkg/index.js';
import { TenorQuantWorkerClient, ValidationError } from '../pkg/client.js';
import type {
  BookEnvelope,
  HullWhiteWwrSpec,
  MarketSpec,
  ModelTemplate,
  StructuredTemplate,
  TradeEnvelope,
} from '../pkg/types.js';

const initialization = init({ module_or_path: new Uint8Array() });
const packageVersion: string = version();
const date: string = date_add_days('2026-02-28', 1);
const discount: number = discount_factor(0.04, 2.0);
const forward: number = covered_interest_forward(1.2, 0.98, 0.95);
const hash: string = snapshot_hash('{}');
const payoffJson: string = validate_payoff_dsl('');
const expandedJson: string | undefined = expand_structured_payoff_json('{}');
const simmMargin: number = compute_simm_public_json('{}');
const tradeEnvelopeJson: string = validate_trade_import_json('envelope', '{}');
const wwrJson: string = compute_hull_white_wwr_cva_json('{}');

set_show_handler((_html: string) => {});
setShowHandler((_html: string) => {});
const facadeQuotes: Quotes = datasets.g10CrossCurrencyQuotes();
const csvBook: Book = Book.fromCsv(datasets.file('trades.csv'));
const deskMkt: Market = datasets.calibrateDeskMarket(datasets.deskQuotes());
const deskRep = csvBook.report(deskMkt, datasets.calibrateDeskMarket(datasets.deskNextQuotes()), 'USD');
const parsedPayoff = validatePayoffDsl('payoff "X" currency USD collateral USD {}');

const sampleMarketSpec: MarketSpec = {
  schema_version: 1,
  allow_provisional: false,
  stages: [{ type: 'rate_curve', convention: 'USD.SOFR.OIS', tenors: ['1Y', '5Y'] }],
};

const sampleTrade: TradeEnvelope = {
  schema_version: 1,
  trade_id: 'TS-OIS-1',
  quantity: 1.0,
  payload: {
    type: 'ois',
    convention: 'USD.SOFR.OIS',
    tenor: '5Y',
    notional: 1_000_000,
    pay_fixed: true,
  },
};

const sampleBook: BookEnvelope = {
  schema_version: 1,
  trades: [sampleTrade],
};

const sampleModel: ModelTemplate = {
  schema_version: 1,
  id: 'HYB.USDJPY',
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
};

const sampleWwr: HullWhiteWwrSpec = {
  times: [1.0],
  exposures: [[1.0]],
  discount_factors: [0.96],
  market_survival_probabilities: [0.98],
  lgd: 0.6,
  wwr_slope_b: 0.25,
};

export {
  Book,
  Market,
  Quotes,
  TenorQuantWorkerClient,
  Trade,
  ValidationError,
  csvBook,
  dataset_g10_cross_currency_quotes,
  date,
  deskMkt,
  deskRep,
  discount,
  expandedJson,
  facadeQuotes,
  forward,
  hash,
  initialization,
  packageVersion,
  parsedPayoff,
  payoffJson,
  sampleBook,
  sampleMarketSpec,
  sampleModel,
  sampleTrade,
  sampleWwr,
  simmMargin,
  tradeEnvelopeJson,
  wwrJson,
};
export type { StructuredTemplate };
