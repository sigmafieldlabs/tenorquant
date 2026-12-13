/// <reference lib="esnext.disposable" />

import type {
  BookEnvelope,
  CrifDocument,
  HullWhiteWwrSpec,
  MarketSpec,
  MarketStageSpec,
  ModelTemplate,
  Payoff,
  StructuredTemplate,
  TradeEnvelope,
} from './types.js';
import type { InitInput, InitOutput, SyncInitInput } from './tenorquant.js';

export type { InitInput, InitOutput, SyncInitInput };

export interface OutcomeDisplay {
  readonly reportText: string;
  readonly reportHtml: string;
  toString(): string;
  show(element?: unknown): boolean | string;
}

export interface TradeValuationOutcome extends OutcomeDisplay {
  readonly tradeId: string;
  readonly pv: number;
  readonly currency: string;
  readonly parRateOrSpread: number | null;
}

export interface RiskOutcome extends OutcomeDisplay {
  readonly tradeId?: string;
  readonly pv: number;
  readonly currency: string;
  readonly quoteKeys: string[];
  readonly delta: Float64Array;
  readonly gamma?: Float64Array;
  readonly totalCs01?: number;
  readonly totalJumpToDefault?: number;
}

export interface BookPositionPv {
  readonly tradeId: string;
  readonly nativePv: number;
  readonly pv: number;
}

export interface BookValuationOutcome extends OutcomeDisplay {
  readonly totalPv: number;
  readonly currency: string;
  readonly positions: BookPositionPv[];
}

export interface ExplainOutcome extends OutcomeDisplay {
  readonly totalPnl: number;
  readonly carry: number;
  readonly unexplained: number;
}

export interface VarOutcome {
  readonly confidence: number;
  readonly var: number;
  readonly expectedShortfall: number;
}

export interface CommonTradeOptions {
  quantity?: number;
  conversionPair?: string;
  desk?: string;
  strategy?: string;
  counterparty?: string;
  csa?: string;
  tradeDate?: string;
  valuationPolicy?: Record<string, unknown>;
  conventionOverrides?: Record<string, unknown>;
}

export declare class Report {
  private constructor();
  readonly title: string;
  readonly subtitle: string;
  toText(): string;
  toString(): string;
  toHtml(): string;
  show(element?: unknown): boolean | string;
  free(): void;
  [Symbol.dispose](): void;
}

export declare class Quotes {
  private constructor();
  static fromPairs(asOf: string, pairs: Record<string, number> | Array<[string, number]> | string): Quotes;
  static fromPairsJson(asOf: string, pairsJson: string): Quotes;
  static fromCsv(asOf: string, csvText: string): Quotes;
  static fromSnapshotJson(snapshotJson: string): Quotes;
  toSnapshotJson(): string;
  asOfDate(): string;
  hash(): string;
  len(): number;
  isEmpty(): boolean;
  free(): void;
  [Symbol.dispose](): void;
}

export declare class Market {
  private constructor();
  static calibrate(
    quotes: Quotes,
    specOrStages:
      | string
      | MarketStageSpec[]
      | { stages: MarketStageSpec[]; allowProvisional?: boolean; allow_provisional?: boolean; schema_version?: number }
      | MarketSpec,
  ): Market;
  asOfDate(): string;
  discountFactor(currency: string, date: string): number;
  discountFactorsBatch(currency: string, datesCsv: string): Float64Array;
  zeroRate(currency: string, date: string): number;
  forwardRate(index: string, start: string, end: string): number;
  fxSpot(pair: string): number;
  fxForward(pair: string, settlement: string): number;
  survivalProbability(creditId: string, date: string): number;
  swaptionVol(
    convention: string,
    expiryYears: number,
    swapTenorYears: number,
    forward: number,
    strike: number,
  ): number;
  capletVol(index: string, expiryYears: number, strike: number): number;
  fxVol(pair: string, expiry: string, strike: number): number;
  equitySpot(index: string): number;
  equityForward(index: string, delivery: string): number;
  equityVol(contractId: string, expiry: string, strike: number): number;
  commodityForward(index: string, contractMonth: string): number;
  cpiValue(cpiCurveId: string, date: string): number;
  curveDiscountFactor(curveId: string, date: string): number;
  curveZeroRate(curveId: string, date: string): number;
  curveIds(): string[];
  report(): Report;
  free(): void;
  [Symbol.dispose](): void;
}

export declare class Trade {
  private constructor();
  static fromJson(trade: string | TradeEnvelope | Record<string, unknown>): Trade;
  static structured(
    template: string | StructuredTemplate | Record<string, unknown>,
    models?: string | Array<ModelTemplate | Record<string, unknown>>,
  ): Trade;
  static ois(
    tradeId: string,
    convention: string,
    tenor: string,
    options: CommonTradeOptions & {
      notional: number;
      fixedRate?: number;
      payFixed?: boolean;
      clearingProfile?: string;
    },
  ): Trade;
  static fxForward(
    tradeId: string,
    pair: string,
    settlementOrTenor: string,
    options: CommonTradeOptions & { baseNotional: number; fixedForward?: number },
  ): Trade;
  static rfrXcs(
    tradeId: string,
    baseOisConvention: string,
    quoteOisConvention: string,
    tenor: string,
    options: CommonTradeOptions & {
      baseNotional: number;
      baseSpread?: number;
      initialFxRate?: number;
      payBase?: boolean;
      clearingProfile?: string;
    },
  ): Trade;
  static cds(
    tradeId: string,
    creditId: string,
    maturityOrTenor: string,
    options: CommonTradeOptions & {
      notional: number;
      coupon?: number;
      recoveryRate?: number;
      protectionBuyer?: boolean;
    },
  ): Trade;
  static swaption(
    tradeId: string,
    convention: string,
    expiryTenor: string,
    swapTenor: string,
    options: CommonTradeOptions & {
      notional: number;
      strike?: number;
      payer?: boolean;
      long?: boolean;
      settlement?: 'physical' | 'collateralized_cash_price' | 'par_yield_curve';
    },
  ): Trade;
  static fxOption(
    tradeId: string,
    pair: string,
    expiryOrTenor: string,
    options: CommonTradeOptions & {
      strike: number;
      baseNotional: number;
      call?: boolean;
      settlementCurrency?: string;
      volatility?: number;
    },
  ): Trade;
  static indexOption(
    tradeId: string,
    contractId: string,
    expiryOrMonth: string,
    options: CommonTradeOptions & {
      strike: number;
      call?: boolean;
      contracts?: number;
      long?: boolean;
      volatility?: number;
    },
  ): Trade;
  static fromPayload(
    tradeId: string,
    payload: Record<string, unknown>,
    options?: CommonTradeOptions,
  ): Trade;
  withPolicy(
    valuationPolicy: Record<string, unknown>,
    conventionOverrides?: Record<string, unknown> | null,
  ): Trade;
  toJson(): string;
  id(): string;
  summary(): string;
  valuation(market: Market): TradeValuationOutcome;
  risk(market: Market, optionsOrGamma?: boolean | { gamma?: boolean }): RiskOutcome;
  free(): void;
  [Symbol.dispose](): void;
}

export declare class Book {
  private constructor();
  static fromTrades(trades: Iterable<Trade>): Book;
  static fromCsv(csvText: string): Book;
  static fromJson(book: string | BookEnvelope | Record<string, unknown>): Book;
  toJson(): string;
  len(): number;
  isEmpty(): boolean;
  valuation(
    market: Market,
    reportingCurrency?: string | { reportingCurrency?: string },
  ): BookValuationOutcome;
  risk(
    market: Market,
    currencyOrOptions?: string | { reportingCurrency?: string; gamma?: boolean },
    gamma?: boolean,
  ): RiskOutcome;
  historicalVar(pnl: Float64Array | number[], confidence?: number): VarOutcome;
  parametricVar(meanPnl: number, variancePnl: number, confidence?: number): VarOutcome;
  theta(
    market: Market,
    targetDate: string,
    reportingCurrency?: string | { reportingCurrency?: string },
  ): number;
  scenarios(
    market: Market,
    scenarios: Array<Record<string, unknown>> | string,
    reportingCurrency?: string | { reportingCurrency?: string },
  ): Report;
  explain(
    previousMarket: Market,
    currentMarket: Market,
    currencyOrOptions?: string | { reportingCurrency?: string; secondOrder?: boolean },
    secondOrder?: boolean,
  ): ExplainOutcome;
  report(
    market: Market,
    nextMarketOrOptions?:
      | Market
      | string
      | { nextMarket?: Market | null; reportingCurrency?: string }
      | null,
    reportingCurrency?: string,
  ): Report;
  free(): void;
  [Symbol.dispose](): void;
}

export declare const datasets: {
  file(name: 'quotes.csv' | 'next_quotes.csv' | 'trades.csv' | string): string;
  deskQuotes(): Quotes;
  deskNextQuotes(): Quotes;
  calibrateDeskMarket(quotes: Quotes): Market;
  deskBook(): Book;
  usdRatesQuotes(): Quotes;
  g10CrossCurrencyQuotes(): Quotes;
  g10CrossCurrencyNextQuotes(): Quotes;
  calibrateG10Market(quotes: Quotes): Market;
  sampleBook(): Book;
  equityAndSingleStockQuotes(): Quotes;
  hybridCrossAssetQuotes(): Quotes;
};

export declare function setShowHandler(
  handler?: ((html: string, element?: unknown) => void) | null,
): void;
export declare function validatePayoffDsl(script: string): Payoff;
export declare function computeSimm(crif: CrifDocument | Record<string, unknown> | string): number;
export declare function computeWwrCva(
  spec: HullWhiteWwrSpec | Record<string, unknown> | string,
): { cva: number; alpha: number; b: number; epe_wwr: number[] };
export declare function validateTradeImport(
  formatName: string,
  payload: Record<string, unknown> | string,
): TradeEnvelope;
export declare function priceStructuredTemplate(
  template: StructuredTemplate | Record<string, unknown> | string,
  models: Array<ModelTemplate | Record<string, unknown>> | string,
  market: Market,
): number;
export declare function inspectScheduleReport(spec: Record<string, unknown> | string): Report;
export declare function analyzeSabrSmileReport(spec: Record<string, unknown> | string): Report;
export declare function runBookScenariosReport(
  book: Book,
  market: Market,
  scenarios: Array<Record<string, unknown>> | string,
  reportingCurrency?: string | { reportingCurrency?: string },
): Report;
export declare function analyzeBookVarReport(
  book: Book,
  market: Market,
  spec?: Record<string, unknown> | string,
  reportingCurrency?: string | { reportingCurrency?: string },
): Report;
export declare function analyzeCreditEventReport(spec: Record<string, unknown> | string): Report;
export declare function analyzeBaseCorrelationReport(spec: Record<string, unknown> | string): Report;
export declare function comparePricingEnginesReport(spec?: Record<string, unknown> | string): Report;
export declare function analyzeXvaReport(
  book: Book,
  market: Market,
  spec?: Record<string, unknown> | string,
  reportingCurrency?: string | { reportingCurrency?: string },
): Report;
export declare function analyzeRegulatoryCapitalReport(
  book: Book,
  market: Market,
  spec?: Record<string, unknown> | string,
  reportingCurrency?: string | { reportingCurrency?: string },
): Report;
export declare function analyzeQisAndHedgingReport(spec?: Record<string, unknown> | string): Report;

export {
  compute_hull_white_wwr_cva_json,
  compute_simm_public_json,
  covered_interest_forward,
  dataset_calibrate_desk_market,
  dataset_calibrate_g10_market,
  dataset_desk_book,
  dataset_desk_next_quotes,
  dataset_desk_quotes,
  dataset_equity_and_single_stock_quotes,
  dataset_file,
  dataset_g10_cross_currency_next_quotes,
  dataset_g10_cross_currency_quotes,
  dataset_hybrid_cross_asset_quotes,
  dataset_sample_book,
  dataset_usd_rates_quotes,
  date_add_days,
  discount_factor,
  expand_structured_payoff_json,
  initSync,
  price_structured_template_json,
  set_show_handler,
  snapshot_hash,
  validate_payoff_dsl,
  validate_trade_import_json,
  version,
} from './tenorquant.js';

export default function init(
  module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>,
): Promise<InitOutput>;
