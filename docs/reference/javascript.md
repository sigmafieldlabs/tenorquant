# JavaScript and TypeScript API reference

Generated from the npm package's TypeScript declarations and their JSDoc. Overloads
remain together, and the declaration text is that of this release; do not edit by hand.

## tenorquant

<a id="tenorquant-outcomedisplay"></a>

### OutcomeDisplay

No additional description in the package source.

```typescript
export interface OutcomeDisplay {
  readonly reportText: string;
  readonly reportHtml: string;
  toString(): string;
  show(element?: unknown): boolean | string;
}
```

<a id="tenorquant-tradevaluationoutcome"></a>

### TradeValuationOutcome

No additional description in the package source.

```typescript
export interface TradeValuationOutcome extends OutcomeDisplay {
  readonly tradeId: string;
  readonly pv: number;
  readonly currency: string;
  readonly parRateOrSpread: number | null;
}
```

<a id="tenorquant-riskoutcome"></a>

### RiskOutcome

No additional description in the package source.

```typescript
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
```

<a id="tenorquant-bookpositionpv"></a>

### BookPositionPv

No additional description in the package source.

```typescript
export interface BookPositionPv {
  readonly tradeId: string;
  readonly nativePv: number;
  readonly pv: number;
}
```

<a id="tenorquant-bookvaluationoutcome"></a>

### BookValuationOutcome

No additional description in the package source.

```typescript
export interface BookValuationOutcome extends OutcomeDisplay {
  readonly totalPv: number;
  readonly currency: string;
  readonly positions: BookPositionPv[];
}
```

<a id="tenorquant-explainoutcome"></a>

### ExplainOutcome

No additional description in the package source.

```typescript
export interface ExplainOutcome extends OutcomeDisplay {
  readonly totalPnl: number;
  readonly carry: number;
  readonly unexplained: number;
}
```

<a id="tenorquant-varoutcome"></a>

### VarOutcome

No additional description in the package source.

```typescript
export interface VarOutcome {
  readonly confidence: number;
  readonly var: number;
  readonly expectedShortfall: number;
}
```

<a id="tenorquant-commontradeoptions"></a>

### CommonTradeOptions

No additional description in the package source.

```typescript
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
```

<a id="tenorquant-report"></a>

### Report

No additional description in the package source.

```typescript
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
```

<a id="tenorquant-quotes"></a>

### Quotes

No additional description in the package source.

```typescript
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
```

<a id="tenorquant-market"></a>

### Market

No additional description in the package source.

```typescript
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
```

<a id="tenorquant-trade"></a>

### Trade

No additional description in the package source.

```typescript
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
```

<a id="tenorquant-book"></a>

### Book

No additional description in the package source.

```typescript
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
```

<a id="tenorquant-datasets"></a>

### datasets

No additional description in the package source.

```typescript
export declare const datasets: {
  file(name: 'quotes.csv' | 'next_quotes.csv' | 'trades.csv' | string): string;
```

<a id="tenorquant-setshowhandler"></a>

### setShowHandler

No additional description in the package source.

```typescript
export declare function setShowHandler(
  handler?: ((html: string, element?: unknown) => void) | null,
): void;
```

<a id="tenorquant-validatepayoffdsl"></a>

### validatePayoffDsl

No additional description in the package source.

```typescript
export declare function validatePayoffDsl(script: string): Payoff;
```

<a id="tenorquant-computesimm"></a>

### computeSimm

No additional description in the package source.

```typescript
export declare function computeSimm(crif: CrifDocument | Record<string, unknown> | string): number;
```

<a id="tenorquant-computewwrcva"></a>

### computeWwrCva

No additional description in the package source.

```typescript
export declare function computeWwrCva(
  spec: HullWhiteWwrSpec | Record<string, unknown> | string,
): { cva: number; alpha: number; b: number; epe_wwr: number[] };
```

<a id="tenorquant-validatetradeimport"></a>

### validateTradeImport

No additional description in the package source.

```typescript
export declare function validateTradeImport(
  formatName: string,
  payload: Record<string, unknown> | string,
): TradeEnvelope;
```

<a id="tenorquant-pricestructuredtemplate"></a>

### priceStructuredTemplate

No additional description in the package source.

```typescript
export declare function priceStructuredTemplate(
  template: StructuredTemplate | Record<string, unknown> | string,
  models: Array<ModelTemplate | Record<string, unknown>> | string,
  market: Market,
): number;
```

<a id="tenorquant-inspectschedulereport"></a>

### inspectScheduleReport

No additional description in the package source.

```typescript
export declare function inspectScheduleReport(spec: Record<string, unknown> | string): Report;
```

<a id="tenorquant-analyzesabrsmilereport"></a>

### analyzeSabrSmileReport

No additional description in the package source.

```typescript
export declare function analyzeSabrSmileReport(spec: Record<string, unknown> | string): Report;
```

<a id="tenorquant-runbookscenariosreport"></a>

### runBookScenariosReport

No additional description in the package source.

```typescript
export declare function runBookScenariosReport(
  book: Book,
  market: Market,
  scenarios: Array<Record<string, unknown>> | string,
  reportingCurrency?: string | { reportingCurrency?: string },
): Report;
```

<a id="tenorquant-analyzebookvarreport"></a>

### analyzeBookVarReport

No additional description in the package source.

```typescript
export declare function analyzeBookVarReport(
  book: Book,
  market: Market,
  spec?: Record<string, unknown> | string,
  reportingCurrency?: string | { reportingCurrency?: string },
): Report;
```

<a id="tenorquant-analyzecrediteventreport"></a>

### analyzeCreditEventReport

No additional description in the package source.

```typescript
export declare function analyzeCreditEventReport(spec: Record<string, unknown> | string): Report;
```

<a id="tenorquant-analyzebasecorrelationreport"></a>

### analyzeBaseCorrelationReport

No additional description in the package source.

```typescript
export declare function analyzeBaseCorrelationReport(spec: Record<string, unknown> | string): Report;
```

<a id="tenorquant-comparepricingenginesreport"></a>

### comparePricingEnginesReport

No additional description in the package source.

```typescript
export declare function comparePricingEnginesReport(spec?: Record<string, unknown> | string): Report;
```

<a id="tenorquant-analyzexvareport"></a>

### analyzeXvaReport

No additional description in the package source.

```typescript
export declare function analyzeXvaReport(
  book: Book,
  market: Market,
  spec?: Record<string, unknown> | string,
  reportingCurrency?: string | { reportingCurrency?: string },
): Report;
```

<a id="tenorquant-analyzeregulatorycapitalreport"></a>

### analyzeRegulatoryCapitalReport

No additional description in the package source.

```typescript
export declare function analyzeRegulatoryCapitalReport(
  book: Book,
  market: Market,
  spec?: Record<string, unknown> | string,
  reportingCurrency?: string | { reportingCurrency?: string },
): Report;
```

<a id="tenorquant-analyzeqisandhedgingreport"></a>

### analyzeQisAndHedgingReport

No additional description in the package source.

```typescript
export declare function analyzeQisAndHedgingReport(spec?: Record<string, unknown> | string): Report;
```

<a id="tenorquant-init"></a>

### init

No additional description in the package source.

```typescript
export default function init(
  module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>,
): Promise<InitOutput>;
```

## tenorquant/client.js

<a id="tenorquant-client-js-hullwhitewwrresponse"></a>

### HullWhiteWwrResponse

No additional description in the package source.

```typescript
export interface HullWhiteWwrResponse {
  readonly cva: number;
  readonly fitted_log_hazard_intercepts: number[];
  readonly model_survival_probabilities: number[];
}
```

<a id="tenorquant-client-js-validationerror"></a>

### ValidationError

No additional description in the package source.

```typescript
export declare class ValidationError extends Error {
  readonly issues: ValidationIssue[];
  constructor(message: string, issues: ValidationIssue[]);
}
```

<a id="tenorquant-client-js-fixingworkerentry"></a>

### FixingWorkerEntry

No additional description in the package source.

```typescript
export interface FixingWorkerEntry {
  readonly index: string;
  readonly date: string;
  readonly value: number;
  readonly revised?: boolean;
}
```

<a id="tenorquant-client-js-quotesworkerinput"></a>

### QuotesWorkerInput

No additional description in the package source.

```typescript
export interface QuotesWorkerInput {
  readonly asOf?: string;
  readonly pairs?: Record<string, number> | Array<[string, number]>;
  readonly fixings?: FixingWorkerEntry[];
  readonly csv?: string;
  readonly snapshotJson?: string;
}
```

<a id="tenorquant-client-js-bookvaluationresponse"></a>

### BookValuationResponse

No additional description in the package source.

```typescript
export interface BookValuationResponse {
  readonly totalPv: number;
  readonly currency: string;
  readonly positions: Array<{ tradeId: string; nativePv: number; pv: number }>;
  readonly reportText: string;
  readonly reportHtml: string;
}
```

<a id="tenorquant-client-js-bookexplainresponse"></a>

### BookExplainResponse

No additional description in the package source.

```typescript
export interface BookExplainResponse {
  readonly totalPnl: number;
  readonly carry: number;
  readonly unexplained: number;
  readonly reportText: string;
  readonly reportHtml: string;
}
```

<a id="tenorquant-client-js-tenorquantworkerclient"></a>

### TenorQuantWorkerClient

No additional description in the package source.

```typescript
export declare class TenorQuantWorkerClient {
  static create(workerUrl?: URL | string): Promise<TenorQuantWorkerClient>;
  request<T = unknown>(method: string, params?: Record<string, unknown>): Promise<T>;
  version(): Promise<string>;
  validatePayoffDsl(script: string): Promise<string>;
  computeSimm(crif: CrifDocument | string): Promise<number>;
  computeWwrCva(spec: HullWhiteWwrSpec | string): Promise<HullWhiteWwrResponse>;
  calibrateAndValueBook(params: {
    quotes: QuotesWorkerInput;
    marketSpec: MarketSpec | string;
    book: BookEnvelope | string;
    reportingCurrency?: string;
  }): Promise<BookValuationResponse>;
  calibrateAndRiskBook(params: {
    quotes: QuotesWorkerInput;
    marketSpec: MarketSpec | string;
    book: BookEnvelope | string;
    reportingCurrency?: string;
    gamma?: boolean;
  }): Promise<WorkerRiskResponse>;
  priceStructuredTemplate(params: {
    quotes: QuotesWorkerInput;
    marketSpec: MarketSpec | string;
    template: StructuredTemplate | string;
    models?: ModelTemplate[] | string;
  }): Promise<number>;
  runSampleG10Explain(params?: {
    reportingCurrency?: string;
    secondOrder?: boolean;
  }): Promise<BookExplainResponse>;
  importInteropTrade(
    format: 'envelope' | 'cdm' | 'fpml' | string,
    payload: Record<string, unknown> | string,
  ): Promise<TradeEnvelope>;
  terminate(): Promise<void>;
}
```

## tenorquant/types

<a id="tenorquant-types-barrierdirection"></a>

### BarrierDirection

No additional description in the package source.

```typescript
export type BarrierDirection = "down" | "up";
```

<a id="tenorquant-types-barrierknock"></a>

### BarrierKnock

No additional description in the package source.

```typescript
export type BarrierKnock = "out" | "in";
```

<a id="tenorquant-types-barriermonitoringcontinuous"></a>

### BarrierMonitoringContinuous

No additional description in the package source.

```typescript
export interface BarrierMonitoringContinuous {
  readonly kind: "continuous";
}
```

<a id="tenorquant-types-barriermonitoringdiscrete"></a>

### BarrierMonitoringDiscrete

No additional description in the package source.

```typescript
export interface BarrierMonitoringDiscrete {
  readonly kind: "discrete";
  readonly times: number[];
}
```

<a id="tenorquant-types-barriermonitoring"></a>

### BarrierMonitoring

No additional description in the package source.

```typescript
export type BarrierMonitoring = BarrierMonitoringContinuous | BarrierMonitoringDiscrete;
```

<a id="tenorquant-types-barrierspec"></a>

### BarrierSpec

No additional description in the package source.

```typescript
export interface BarrierSpec {
  readonly knock: BarrierKnock;
  readonly lower_level?: number | null;
  readonly upper_level?: number | null;
  readonly rebate?: number;
  readonly monitoring: BarrierMonitoring;
}
```

<a id="tenorquant-types-binaryop"></a>

### BinaryOp

No additional description in the package source.

```typescript
export type BinaryOp = "add" | "sub" | "mul" | "div" | "min" | "max" | "pow";
```

<a id="tenorquant-types-bookenvelope"></a>

### BookEnvelope

No additional description in the package source.

```typescript
export interface BookEnvelope {
  readonly schema_version: number;
  readonly trades: TradeEnvelope[];
}
```

<a id="tenorquant-types-businessdayconvention"></a>

### BusinessDayConvention

No additional description in the package source.

```typescript
export type BusinessDayConvention = "unadjusted" | "following" | "modified_following" | "preceding" | "modified_preceding";
```

<a id="tenorquant-types-cmsreplicationconfig"></a>

### CmsReplicationConfig

No additional description in the package source.

```typescript
export interface CmsReplicationConfig {
  readonly lower_strike: number;
  readonly upper_strike: number;
  readonly quadrature_intervals: number;
}
```

<a id="tenorquant-types-compareop"></a>

### CompareOp

No additional description in the package source.

```typescript
export type CompareOp = "lt" | "le" | "gt" | "ge";
```

<a id="tenorquant-types-compoundingmethod"></a>

### CompoundingMethod

No additional description in the package source.

```typescript
export type CompoundingMethod = "compounding" | "averaging";
```

<a id="tenorquant-types-condcompare"></a>

### CondCompare

No additional description in the package source.

```typescript
export interface CondCompare {
  readonly cond: "compare";
  readonly cmp_op: CompareOp;
  readonly left: Expr;
  readonly right: Expr;
}
```

<a id="tenorquant-types-condbetween"></a>

### CondBetween

No additional description in the package source.

```typescript
export interface CondBetween {
  readonly cond: "between";
  readonly value: Expr;
  readonly lower: Expr;
  readonly upper: Expr;
}
```

<a id="tenorquant-types-condand"></a>

### CondAnd

No additional description in the package source.

```typescript
export interface CondAnd {
  readonly cond: "and";
  readonly left: Cond;
  readonly right: Cond;
}
```

<a id="tenorquant-types-condor"></a>

### CondOr

No additional description in the package source.

```typescript
export interface CondOr {
  readonly cond: "or";
  readonly left: Cond;
  readonly right: Cond;
}
```

<a id="tenorquant-types-condnot"></a>

### CondNot

No additional description in the package source.

```typescript
export interface CondNot {
  readonly cond: "not";
  readonly arg: Cond;
}
```

<a id="tenorquant-types-cond"></a>

### Cond

No additional description in the package source.

```typescript
export type Cond = CondCompare | CondBetween | CondAnd | CondOr | CondNot;
```

<a id="tenorquant-types-contractmonth"></a>

### ContractMonth

No additional description in the package source.

```typescript
export interface ContractMonth {
  readonly year: number;
  readonly month: number;
}
```

<a id="tenorquant-types-conventionoverridesspec"></a>

### ConventionOverridesSpec

No additional description in the package source.

```typescript
export interface ConventionOverridesSpec {
  readonly spot_lag?: number | null;
  readonly effective_date?: Date | null;
  readonly maturity_date?: Date | null;
  readonly payment_lag?: number | null;
  readonly fixing_lag?: number | null;
  readonly fixed_frequency?: Frequency | null;
  readonly floating_frequency?: Frequency | null;
  readonly fixed_day_count?: DayCount | null;
  readonly floating_day_count?: DayCount | null;
  readonly business_day_convention?: BusinessDayConvention | null;
  readonly accrual_calendar?: string | null;
  readonly payment_calendar?: string | null;
  readonly roll?: RollConvention | null;
  readonly stub?: StubConvention | null;
  readonly schedule_direction?: GenerationDirection | null;
  readonly notional_profile?: NotionalProfileSpec | null;
  readonly rfr_method?: CompoundingMethod | null;
  readonly lookback_days?: number | null;
  readonly lockout_days?: number | null;
  readonly observation_shift?: boolean | null;
  readonly spread_handling?: SpreadHandling | null;
  readonly rate_rounding?: number | null;
  readonly current_period_fixing?: number | null;
  readonly seasoned_fixings?: DealFixingOverrideSpec[];
  readonly volatility_day_count?: DayCount | null;
  readonly fx_delta_convention?: string | null;
  readonly fx_expiry_cutoff?: string | null;
  readonly delivery_date?: Date | null;
  readonly cash_settlement_days?: number | null;
  readonly doc_clause?: string | null;
  readonly equity_repo_spread?: number | null;
  readonly equity_flat_dividend_yield?: number | null;
  readonly discrete_dividends?: DiscreteDividendOverrideSpec[];
}
```

<a id="tenorquant-types-convertiblecallputevent"></a>

### ConvertibleCallPutEvent

No additional description in the package source.

```typescript
export interface ConvertibleCallPutEvent {
  readonly time: number;
  readonly clean_call_price?: number | null;
  readonly soft_call_trigger?: number | null;
  readonly clean_put_price?: number | null;
}
```

<a id="tenorquant-types-copulaconstituentspec"></a>

### CopulaConstituentSpec

No additional description in the package source.

```typescript
export interface CopulaConstituentSpec {
  readonly credit: CreditKeyTemplateSpec;
  readonly weight: number;
  readonly recovery_rate: number;
}
```

<a id="tenorquant-types-creditkeytemplatespec"></a>

### CreditKeyTemplateSpec

No additional description in the package source.

```typescript
export interface CreditKeyTemplateSpec {
  readonly entity: StrongId;
  readonly tier: StrongId;
  readonly doc_clause: StrongId;
  readonly currency: Currency;
}
```

<a id="tenorquant-types-crifdocument"></a>

### CrifDocument

No additional description in the package source.

```typescript
export interface CrifDocument {
  readonly schema_version: number;
  readonly portfolio_id: string;
  readonly calculation_currency: string;
  readonly records: CrifRecord[];
}
```

<a id="tenorquant-types-crifrecord"></a>

### CrifRecord

No additional description in the package source.

```typescript
export interface CrifRecord {
  readonly trade_id?: string | null;
  readonly risk_type: CrifRiskType;
  readonly qualifier: string;
  readonly bucket: string;
  readonly label1: string;
  readonly label2?: string;
  readonly amount_usd: number;
}
```

<a id="tenorquant-types-crifrisktype"></a>

### CrifRiskType

No additional description in the package source.

```typescript
export type CrifRiskType = "Risk_IRCurve" | "Risk_IRVol" | "Risk_FX" | "Risk_FXVol" | "Risk_CreditQ" | "Risk_CreditVol" | "Risk_Equity" | "Risk_EquityVol" | "Risk_Commodity" | "Risk_CommodityVol";
```

<a id="tenorquant-types-csaspec"></a>

### CsaSpec

No additional description in the package source.

```typescript
export interface CsaSpec {
  readonly schema_version: number;
  readonly id: StrongId;
  readonly base_currency: Currency;
  readonly eligible_currencies: Currency[];
  readonly collateral_spreads?: Record<string, unknown>;
  readonly threshold_cpty: number;
  readonly threshold_own: number;
  readonly mta_cpty: number;
  readonly mta_own: number;
  readonly independent_amount?: number;
  readonly mpor_days: number;
  readonly rehypothecable: boolean;
}
```

<a id="tenorquant-types-currency"></a>

### Currency

No additional description in the package source.

```typescript
export type Currency = string;
```

<a id="tenorquant-types-curveframeworkmode"></a>

### CurveFrameworkMode

No additional description in the package source.

```typescript
export type CurveFrameworkMode = "default" | "mono_curve" | "bi_curve" | "multi_curve_csa" | "custom_curves";
```

<a id="tenorquant-types-date"></a>

### Date

No additional description in the package source.

```typescript
export type Date = string;
```

<a id="tenorquant-types-daycount"></a>

### DayCount

No additional description in the package source.

```typescript
export type DayCount = "act_360" | "act_365_f" | "act_365_l" | "act_act_isda" | "act_act_icma" | "thirty360_bond_basis" | "thirty_e360" | "thirty360_eurobond" | "thirty_e360_isda" | "one_one" | "bus252";
```

<a id="tenorquant-types-dealfixingoverridespec"></a>

### DealFixingOverrideSpec

No additional description in the package source.

```typescript
export interface DealFixingOverrideSpec {
  readonly index?: string | null;
  readonly date: Date;
  readonly value: number;
}
```

<a id="tenorquant-types-directcreditinputkind"></a>

### DirectCreditInputKind

No additional description in the package source.

```typescript
export type DirectCreditInputKind = "hazard_rate" | "survival_probability";
```

<a id="tenorquant-types-directrateinputkind"></a>

### DirectRateInputKind

No additional description in the package source.

```typescript
export type DirectRateInputKind = "zero_rate" | "discount_factor";
```

<a id="tenorquant-types-discretedividendoverridespec"></a>

### DiscreteDividendOverrideSpec

No additional description in the package source.

```typescript
export interface DiscreteDividendOverrideSpec {
  readonly ex_date: Date;
  readonly amount: number;
}
```

<a id="tenorquant-types-enginespecclosedform"></a>

### EngineSpecClosedForm

No additional description in the package source.

```typescript
export interface EngineSpecClosedForm {
  readonly engine: "closed_form";
}
```

<a id="tenorquant-types-enginespeccos"></a>

### EngineSpecCos

No additional description in the package source.

```typescript
export interface EngineSpecCos {
  readonly engine: "cos";
  readonly expansion_terms: number;
  readonly truncation_std_devs: number;
}
```

<a id="tenorquant-types-enginespeccarrmadan"></a>

### EngineSpecCarrMadan

No additional description in the package source.

```typescript
export interface EngineSpecCarrMadan {
  readonly engine: "carr_madan";
  readonly grid_points: number;
  readonly damping_alpha: number;
  readonly frequency_step: number;
}
```

<a id="tenorquant-types-enginespectrinomialtree"></a>

### EngineSpecTrinomialTree

No additional description in the package source.

```typescript
export interface EngineSpecTrinomialTree {
  readonly engine: "trinomial_tree";
  readonly steps: number;
}
```

<a id="tenorquant-types-enginespecpde1d"></a>

### EngineSpecPde1D

No additional description in the package source.

```typescript
export interface EngineSpecPde1D {
  readonly engine: "pde1_d";
  readonly space_steps: number;
  readonly time_steps: number;
  readonly std_devs: number;
  readonly rannacher_steps: number;
}
```

<a id="tenorquant-types-enginespecpde2d"></a>

### EngineSpecPde2D

No additional description in the package source.

```typescript
export interface EngineSpecPde2D {
  readonly engine: "pde2_d";
  readonly x_steps: number;
  readonly y_steps: number;
  readonly time_steps: number;
  readonly std_devs: number;
  readonly theta: number;
}
```

<a id="tenorquant-types-enginespecmontecarlo"></a>

### EngineSpecMonteCarlo

No additional description in the package source.

```typescript
export interface EngineSpecMonteCarlo {
  readonly engine: "monte_carlo";
  readonly paths: number;
  readonly seed: number;
  readonly quasi_random: boolean;
  readonly antithetic: boolean;
  readonly brownian_bridge: boolean;
  readonly lsmc_basis?: LsmcBasisSpec | null;
  readonly smoothing_half_width?: number | null;
}
```

<a id="tenorquant-types-enginespec"></a>

### EngineSpec

No additional description in the package source.

```typescript
export type EngineSpec = EngineSpecClosedForm | EngineSpecCos | EngineSpecCarrMadan | EngineSpecTrinomialTree | EngineSpecPde1D | EngineSpecPde2D | EngineSpecMonteCarlo;
```

<a id="tenorquant-types-exprconst"></a>

### ExprConst

No additional description in the package source.

```typescript
export interface ExprConst {
  readonly op: "const";
  readonly value: number;
}
```

<a id="tenorquant-types-exprvar"></a>

### ExprVar

No additional description in the package source.

```typescript
export interface ExprVar {
  readonly op: "var";
  readonly name: string;
}
```

<a id="tenorquant-types-exprobserve"></a>

### ExprObserve

No additional description in the package source.

```typescript
export interface ExprObserve {
  readonly op: "observe";
  readonly observable: string;
  readonly date: Date;
}
```

<a id="tenorquant-types-exprunary"></a>

### ExprUnary

No additional description in the package source.

```typescript
export interface ExprUnary {
  readonly op: "unary";
  readonly unary_op: UnaryOp;
  readonly arg: Expr;
}
```

<a id="tenorquant-types-exprbinary"></a>

### ExprBinary

No additional description in the package source.

```typescript
export interface ExprBinary {
  readonly op: "binary";
  readonly binary_op: BinaryOp;
  readonly left: Expr;
  readonly right: Expr;
}
```

<a id="tenorquant-types-exprselect"></a>

### ExprSelect

No additional description in the package source.

```typescript
export interface ExprSelect {
  readonly op: "select";
  readonly cond: Cond;
  readonly then_expr: Expr;
  readonly else_expr: Expr;
}
```

<a id="tenorquant-types-expr"></a>

### Expr

No additional description in the package source.

```typescript
export type Expr = ExprConst | ExprVar | ExprObserve | ExprUnary | ExprBinary | ExprSelect;
```

<a id="tenorquant-types-frequency"></a>

### Frequency

No additional description in the package source.

```typescript
export type Frequency = "daily" | "weekly" | "monthly" | "quarterly" | "semi_annual" | "annual";
```

<a id="tenorquant-types-fundingpolicymode"></a>

### FundingPolicyMode

No additional description in the package source.

```typescript
export type FundingPolicyMode = "collateralized" | "discount_on_funding" | "explicit_fva";
```

<a id="tenorquant-types-fxtouchkindonetouch"></a>

### FxTouchKindOneTouch

No additional description in the package source.

```typescript
export interface FxTouchKindOneTouch {
  readonly kind: "one_touch";
  readonly direction: BarrierDirection;
  readonly level: number;
}
```

<a id="tenorquant-types-fxtouchkindnotouch"></a>

### FxTouchKindNoTouch

No additional description in the package source.

```typescript
export interface FxTouchKindNoTouch {
  readonly kind: "no_touch";
  readonly direction: BarrierDirection;
  readonly level: number;
}
```

<a id="tenorquant-types-fxtouchkinddoublenotouch"></a>

### FxTouchKindDoubleNoTouch

No additional description in the package source.

```typescript
export interface FxTouchKindDoubleNoTouch {
  readonly kind: "double_no_touch";
  readonly lower: number;
  readonly upper: number;
}
```

<a id="tenorquant-types-fxtouchkinddoubleonetouch"></a>

### FxTouchKindDoubleOneTouch

No additional description in the package source.

```typescript
export interface FxTouchKindDoubleOneTouch {
  readonly kind: "double_one_touch";
  readonly lower: number;
  readonly upper: number;
}
```

<a id="tenorquant-types-fxtouchkind"></a>

### FxTouchKind

No additional description in the package source.

```typescript
export type FxTouchKind = FxTouchKindOneTouch | FxTouchKindNoTouch | FxTouchKindDoubleNoTouch | FxTouchKindDoubleOneTouch;
```

<a id="tenorquant-types-generationdirection"></a>

### GenerationDirection

No additional description in the package source.

```typescript
export type GenerationDirection = "backward" | "forward";
```

<a id="tenorquant-types-hullwhitewwrspec"></a>

### HullWhiteWwrSpec

No additional description in the package source.

```typescript
export interface HullWhiteWwrSpec {
  readonly times: number[];
  readonly exposures: number[][];
  readonly discount_factors: number[];
  readonly market_survival_probabilities: number[];
  readonly lgd: number;
  readonly wwr_slope_b: number;
}
```

<a id="tenorquant-types-interpolationmethodlinear"></a>

### InterpolationMethodLinear

No additional description in the package source.

```typescript
export interface InterpolationMethodLinear {
  readonly method: "linear";
}
```

<a id="tenorquant-types-interpolationmethodloglinear"></a>

### InterpolationMethodLogLinear

No additional description in the package source.

```typescript
export interface InterpolationMethodLogLinear {
  readonly method: "log_linear";
}
```

<a id="tenorquant-types-interpolationmethodlinearzerorate"></a>

### InterpolationMethodLinearZeroRate

No additional description in the package source.

```typescript
export interface InterpolationMethodLinearZeroRate {
  readonly method: "linear_zero_rate";
}
```

<a id="tenorquant-types-interpolationmethodflatforward"></a>

### InterpolationMethodFlatForward

No additional description in the package source.

```typescript
export interface InterpolationMethodFlatForward {
  readonly method: "flat_forward";
}
```

<a id="tenorquant-types-interpolationmethodmonotoneconvex"></a>

### InterpolationMethodMonotoneConvex

No additional description in the package source.

```typescript
export interface InterpolationMethodMonotoneConvex {
  readonly method: "monotone_convex";
}
```

<a id="tenorquant-types-interpolationmethodnaturalcubic"></a>

### InterpolationMethodNaturalCubic

No additional description in the package source.

```typescript
export interface InterpolationMethodNaturalCubic {
  readonly method: "natural_cubic";
}
```

<a id="tenorquant-types-interpolationmethodclampedcubic"></a>

### InterpolationMethodClampedCubic

No additional description in the package source.

```typescript
export interface InterpolationMethodClampedCubic {
  readonly method: "clamped_cubic";
  readonly start_slope: number;
  readonly end_slope: number;
}
```

<a id="tenorquant-types-interpolationmethodbspline"></a>

### InterpolationMethodBSpline

No additional description in the package source.

```typescript
export interface InterpolationMethodBSpline {
  readonly method: "b_spline";
  readonly degree: number;
  readonly basis_count: number;
}
```

<a id="tenorquant-types-interpolationmethod"></a>

### InterpolationMethod

No additional description in the package source.

```typescript
export type InterpolationMethod = InterpolationMethodLinear | InterpolationMethodLogLinear | InterpolationMethodLinearZeroRate | InterpolationMethodFlatForward | InterpolationMethodMonotoneConvex | InterpolationMethodNaturalCubic | InterpolationMethodClampedCubic | InterpolationMethodBSpline;
```

<a id="tenorquant-types-lsmcbasisspecmonomial"></a>

### LsmcBasisSpecMonomial

No additional description in the package source.

```typescript
export interface LsmcBasisSpecMonomial {
  readonly kind: "monomial";
  readonly degree: number;
}
```

<a id="tenorquant-types-lsmcbasisspeclaguerre"></a>

### LsmcBasisSpecLaguerre

No additional description in the package source.

```typescript
export interface LsmcBasisSpecLaguerre {
  readonly kind: "laguerre";
  readonly degree: number;
}
```

<a id="tenorquant-types-lsmcbasisspecweightedlaguerre"></a>

### LsmcBasisSpecWeightedLaguerre

No additional description in the package source.

```typescript
export interface LsmcBasisSpecWeightedLaguerre {
  readonly kind: "weighted_laguerre";
  readonly degree: number;
}
```

<a id="tenorquant-types-lsmcbasisspec"></a>

### LsmcBasisSpec

No additional description in the package source.

```typescript
export type LsmcBasisSpec = LsmcBasisSpecMonomial | LsmcBasisSpecLaguerre | LsmcBasisSpecWeightedLaguerre;
```

<a id="tenorquant-types-marketspec"></a>

### MarketSpec

No additional description in the package source.

```typescript
export interface MarketSpec {
  readonly schema_version: number;
  readonly allow_provisional?: boolean;
  readonly stages: MarketStageSpec[];
}
```

<a id="tenorquant-types-marketstagespecratecurve"></a>

### MarketStageSpecRateCurve

No additional description in the package source.

```typescript
export interface MarketStageSpecRateCurve {
  readonly type: "rate_curve";
  readonly convention: string;
  readonly tenors: string[];
  readonly interpolation?: InterpolationMethod | null;
  readonly day_count?: DayCount | null;
}
```

<a id="tenorquant-types-marketstagespeciborcurve"></a>

### MarketStageSpecIborCurve

No additional description in the package source.

```typescript
export interface MarketStageSpecIborCurve {
  readonly type: "ibor_curve";
  readonly convention: string;
  readonly tenors: string[];
  readonly discount_curve?: string | null;
  readonly interpolation?: InterpolationMethod | null;
}
```

<a id="tenorquant-types-marketstagespecdirectratecurve"></a>

### MarketStageSpecDirectRateCurve

No additional description in the package source.

```typescript
export interface MarketStageSpecDirectRateCurve {
  readonly type: "direct_rate_curve";
  readonly curve_id: string;
  readonly currency?: string | null;
  readonly is_discount_default?: boolean;
  readonly route_index?: string | null;
  readonly input_kind?: DirectRateInputKind;
  readonly compounding?: ZeroCompoundingKind;
  readonly day_count?: DayCount | null;
  readonly interpolation?: InterpolationMethod | null;
  readonly pillars: string[];
}
```

<a id="tenorquant-types-marketstagespecfxspot"></a>

### MarketStageSpecFxSpot

No additional description in the package source.

```typescript
export interface MarketStageSpecFxSpot {
  readonly type: "fx_spot";
  readonly pair: string;
}
```

<a id="tenorquant-types-marketstagespecxcscurve"></a>

### MarketStageSpecXcsCurve

No additional description in the package source.

```typescript
export interface MarketStageSpecXcsCurve {
  readonly type: "xcs_curve";
  readonly base_ois_convention: string;
  readonly quote_ois_convention: string;
  readonly tenors: string[];
  readonly interpolation?: InterpolationMethod | null;
}
```

<a id="tenorquant-types-marketstagespeccdscurve"></a>

### MarketStageSpecCdsCurve

No additional description in the package source.

```typescript
export interface MarketStageSpecCdsCurve {
  readonly type: "cds_curve";
  readonly credit_id: string;
  readonly terms: string[];
  readonly running_coupon: number;
  readonly recovery_rate: number;
  readonly use_upfront?: boolean;
}
```

<a id="tenorquant-types-marketstagespecdirectcreditcurve"></a>

### MarketStageSpecDirectCreditCurve

No additional description in the package source.

```typescript
export interface MarketStageSpecDirectCreditCurve {
  readonly type: "direct_credit_curve";
  readonly credit_id: string;
  readonly input_kind?: DirectCreditInputKind;
  readonly recovery_rate?: number;
  readonly interpolation?: InterpolationMethod | null;
  readonly pillars: string[];
}
```

<a id="tenorquant-types-marketstagespecswaptionatmcube"></a>

### MarketStageSpecSwaptionAtmCube

No additional description in the package source.

```typescript
export interface MarketStageSpecSwaptionAtmCube {
  readonly type: "swaption_atm_cube";
  readonly convention: string;
  readonly expiries: string[];
  readonly swap_tenors: string[];
  readonly model: VolatilityModel;
}
```

<a id="tenorquant-types-marketstagespeccapletsurface"></a>

### MarketStageSpecCapletSurface

No additional description in the package source.

```typescript
export interface MarketStageSpecCapletSurface {
  readonly type: "caplet_surface";
  readonly convention: string;
  readonly tenors: string[];
  readonly strike: number;
  readonly model: VolatilityModel;
}
```

<a id="tenorquant-types-marketstagespecfxvolsurface"></a>

### MarketStageSpecFxVolSurface

No additional description in the package source.

```typescript
export interface MarketStageSpecFxVolSurface {
  readonly type: "fx_vol_surface";
  readonly pair: string;
  readonly expiries: string[];
}
```

<a id="tenorquant-types-marketstagespecfxstrikevolsurface"></a>

### MarketStageSpecFxStrikeVolSurface

No additional description in the package source.

```typescript
export interface MarketStageSpecFxStrikeVolSurface {
  readonly type: "fx_strike_vol_surface";
  readonly pair: string;
  readonly expiries: string[];
  readonly strikes: number[];
}
```

<a id="tenorquant-types-marketstagespecequityspot"></a>

### MarketStageSpecEquitySpot

No additional description in the package source.

```typescript
export interface MarketStageSpecEquitySpot {
  readonly type: "equity_spot";
  readonly index: string;
}
```

<a id="tenorquant-types-marketstagespecequitydividendcurve"></a>

### MarketStageSpecEquityDividendCurve

No additional description in the package source.

```typescript
export interface MarketStageSpecEquityDividendCurve {
  readonly type: "equity_dividend_curve";
  readonly index: string;
  readonly tenors: string[];
}
```

<a id="tenorquant-types-marketstagespecequityssvisurface"></a>

### MarketStageSpecEquitySsviSurface

No additional description in the package source.

```typescript
export interface MarketStageSpecEquitySsviSurface {
  readonly type: "equity_ssvi_surface";
  readonly contract_id: string;
  readonly expiries: string[];
  readonly strikes: number[];
}
```

<a id="tenorquant-types-marketstagespeccommodityforwardcurve"></a>

### MarketStageSpecCommodityForwardCurve

No additional description in the package source.

```typescript
export interface MarketStageSpecCommodityForwardCurve {
  readonly type: "commodity_forward_curve";
  readonly index: string;
  readonly contract_months: string[];
  readonly seasonality?: number[] | null;
}
```

<a id="tenorquant-types-marketstagespeccpicurve"></a>

### MarketStageSpecCpiCurve

No additional description in the package source.

```typescript
export interface MarketStageSpecCpiCurve {
  readonly type: "cpi_curve";
  readonly index: string;
  readonly currency: string;
  readonly base_cpi: number;
  readonly observation_lag_months: number;
  readonly tenors: string[];
  readonly seasonality?: number[] | null;
}
```

<a id="tenorquant-types-marketstagespec"></a>

### MarketStageSpec

No additional description in the package source.

```typescript
export type MarketStageSpec = MarketStageSpecRateCurve | MarketStageSpecIborCurve | MarketStageSpecDirectRateCurve | MarketStageSpecFxSpot | MarketStageSpecXcsCurve | MarketStageSpecCdsCurve | MarketStageSpecDirectCreditCurve | MarketStageSpecSwaptionAtmCube | MarketStageSpecCapletSurface | MarketStageSpecFxVolSurface | MarketStageSpecFxStrikeVolSurface | MarketStageSpecEquitySpot | MarketStageSpecEquityDividendCurve | MarketStageSpecEquitySsviSurface | MarketStageSpecCommodityForwardCurve | MarketStageSpecCpiCurve;
```

<a id="tenorquant-types-modeltemplate"></a>

### ModelTemplate

No additional description in the package source.

```typescript
export interface ModelTemplate {
  readonly schema_version: number;
  readonly id: StrongId;
  readonly spec: ModelTemplateSpec;
}
```

<a id="tenorquant-types-modeltemplatespechullwhite1f"></a>

### ModelTemplateSpecHullWhite1F

No additional description in the package source.

```typescript
export interface ModelTemplateSpecHullWhite1F {
  readonly type: "hull_white1_f";
  readonly currency: Currency;
  readonly discount_curve?: StrongId | null;
  readonly mean_reversion: number;
  readonly volatility: number;
  readonly terminal_horizon: number;
}
```

<a id="tenorquant-types-modeltemplatespecg2plusplus"></a>

### ModelTemplateSpecG2PlusPlus

No additional description in the package source.

```typescript
export interface ModelTemplateSpecG2PlusPlus {
  readonly type: "g2_plus_plus";
  readonly currency: Currency;
  readonly discount_curve?: StrongId | null;
  readonly a: number;
  readonly sigma: number;
  readonly b: number;
  readonly eta: number;
  readonly rho: number;
  readonly terminal_horizon: number;
}
```

<a id="tenorquant-types-modeltemplatespeccheyette"></a>

### ModelTemplateSpecCheyette

No additional description in the package source.

```typescript
export interface ModelTemplateSpecCheyette {
  readonly type: "cheyette";
  readonly currency: Currency;
  readonly discount_curve?: StrongId | null;
  readonly mean_reversion: number;
  readonly base_volatility: number;
  readonly skew_slope: number;
  readonly terminal_horizon: number;
}
```

<a id="tenorquant-types-modeltemplatespecjarrowyildirim"></a>

### ModelTemplateSpecJarrowYildirim

No additional description in the package source.

```typescript
export interface ModelTemplateSpecJarrowYildirim {
  readonly type: "jarrow_yildirim";
  readonly nominal_curve: StrongId;
  readonly real_curve: StrongId;
  readonly base_cpi: number;
  readonly a_n: number;
  readonly sigma_n: number;
  readonly a_r: number;
  readonly sigma_r: number;
  readonly sigma_i: number;
  readonly rho_nr: number;
  readonly rho_ni: number;
  readonly rho_ri: number;
}
```

<a id="tenorquant-types-modeltemplatespecgarmankohlhagen"></a>

### ModelTemplateSpecGarmanKohlhagen

No additional description in the package source.

```typescript
export interface ModelTemplateSpecGarmanKohlhagen {
  readonly type: "garman_kohlhagen";
  readonly pair: string;
  readonly volatility: number;
}
```

<a id="tenorquant-types-modeltemplatespecheston"></a>

### ModelTemplateSpecHeston

No additional description in the package source.

```typescript
export interface ModelTemplateSpecHeston {
  readonly type: "heston";
  readonly pair: string;
  readonly v0: number;
  readonly kappa: number;
  readonly theta: number;
  readonly xi: number;
  readonly rho: number;
}
```

<a id="tenorquant-types-modeltemplatespecdupirelocalvol"></a>

### ModelTemplateSpecDupireLocalVol

No additional description in the package source.

```typescript
export interface ModelTemplateSpecDupireLocalVol {
  readonly type: "dupire_local_vol";
  readonly pair: string;
  readonly surface_id?: StrongId | null;
}
```

<a id="tenorquant-types-modeltemplatespeclocalstochasticvol"></a>

### ModelTemplateSpecLocalStochasticVol

No additional description in the package source.

```typescript
export interface ModelTemplateSpecLocalStochasticVol {
  readonly type: "local_stochastic_vol";
  readonly pair: string;
  readonly surface_id?: StrongId | null;
  readonly v0: number;
  readonly kappa: number;
  readonly theta: number;
  readonly xi: number;
  readonly rho: number;
  readonly mixing_factor: number;
}
```

<a id="tenorquant-types-modeltemplatespecequityblackscholes"></a>

### ModelTemplateSpecEquityBlackScholes

No additional description in the package source.

```typescript
export interface ModelTemplateSpecEquityBlackScholes {
  readonly type: "equity_black_scholes";
  readonly underlying: StrongId;
  readonly currency: Currency;
  readonly volatility: number;
  readonly dividend_plus_borrow_rate?: number;
}
```

<a id="tenorquant-types-modeltemplatespecequityheston"></a>

### ModelTemplateSpecEquityHeston

No additional description in the package source.

```typescript
export interface ModelTemplateSpecEquityHeston {
  readonly type: "equity_heston";
  readonly underlying: StrongId;
  readonly currency: Currency;
  readonly dividend_plus_borrow_rate?: number;
  readonly v0: number;
  readonly kappa: number;
  readonly theta: number;
  readonly xi: number;
  readonly rho: number;
}
```

<a id="tenorquant-types-modeltemplatespectwocurrencyratesfx"></a>

### ModelTemplateSpecTwoCurrencyRatesFx

No additional description in the package source.

```typescript
export interface ModelTemplateSpecTwoCurrencyRatesFx {
  readonly type: "two_currency_rates_fx";
  readonly pair: string;
  readonly a_dom: number;
  readonly sigma_dom: number;
  readonly a_for: number;
  readonly sigma_for: number;
  readonly sigma_fx: number;
  readonly rho_df: number;
  readonly rho_dx: number;
  readonly rho_fx: number;
}
```

<a id="tenorquant-types-modeltemplatespecassetstochasticrates"></a>

### ModelTemplateSpecAssetStochasticRates

No additional description in the package source.

```typescript
export interface ModelTemplateSpecAssetStochasticRates {
  readonly type: "asset_stochastic_rates";
  readonly underlying: StrongId;
  readonly currency: Currency;
  readonly dividend_or_convenience_yield?: number;
  readonly sigma_asset: number;
  readonly a_rate: number;
  readonly sigma_rate: number;
  readonly rho_asset_rate: number;
}
```

<a id="tenorquant-types-modeltemplatespec"></a>

### ModelTemplateSpec

No additional description in the package source.

```typescript
export type ModelTemplateSpec = ModelTemplateSpecHullWhite1F | ModelTemplateSpecG2PlusPlus | ModelTemplateSpecCheyette | ModelTemplateSpecJarrowYildirim | ModelTemplateSpecGarmanKohlhagen | ModelTemplateSpecHeston | ModelTemplateSpecDupireLocalVol | ModelTemplateSpecLocalStochasticVol | ModelTemplateSpecEquityBlackScholes | ModelTemplateSpecEquityHeston | ModelTemplateSpecTwoCurrencyRatesFx | ModelTemplateSpecAssetStochasticRates;
```

<a id="tenorquant-types-notionalprofilespecbullet"></a>

### NotionalProfileSpecBullet

No additional description in the package source.

```typescript
export interface NotionalProfileSpecBullet {
  readonly mode: "bullet";
}
```

<a id="tenorquant-types-notionalprofilespeclinearamortizing"></a>

### NotionalProfileSpecLinearAmortizing

No additional description in the package source.

```typescript
export interface NotionalProfileSpecLinearAmortizing {
  readonly mode: "linear_amortizing";
  readonly final_notional: number;
}
```

<a id="tenorquant-types-notionalprofilespeccustomschedule"></a>

### NotionalProfileSpecCustomSchedule

No additional description in the package source.

```typescript
export interface NotionalProfileSpecCustomSchedule {
  readonly mode: "custom_schedule";
  readonly steps: [Date, number][];
}
```

<a id="tenorquant-types-notionalprofilespec"></a>

### NotionalProfileSpec

No additional description in the package source.

```typescript
export type NotionalProfileSpec = NotionalProfileSpecBullet | NotionalProfileSpecLinearAmortizing | NotionalProfileSpecCustomSchedule;
```

<a id="tenorquant-types-optiontype"></a>

### OptionType

No additional description in the package source.

```typescript
export type OptionType = "call" | "put";
```

<a id="tenorquant-types-payoff"></a>

### Payoff

No additional description in the package source.

```typescript
export interface Payoff {
  readonly schema_version: number;
  readonly name: string;
  readonly reporting_currency: Currency;
  readonly collateral_currency: Currency;
  readonly initial_state?: Record<string, number>;
  readonly events: PayoffEvent[];
}
```

<a id="tenorquant-types-payoffevent"></a>

### PayoffEvent

No additional description in the package source.

```typescript
export interface PayoffEvent {
  readonly decision_date: Date;
  readonly statements: Stmt[];
}
```

<a id="tenorquant-types-pricingsetup"></a>

### PricingSetup

No additional description in the package source.

```typescript
export interface PricingSetup {
  readonly schema_version: number;
  readonly name: string;
  readonly category_assignments: Record<string, ProductModelAssignment>;
  readonly trade_overrides?: Record<string, ProductModelAssignment>;
}
```

<a id="tenorquant-types-productmodelassignment"></a>

### ProductModelAssignment

No additional description in the package source.

```typescript
export interface ProductModelAssignment {
  readonly model_id: StrongId;
  readonly engine: EngineSpec;
}
```

<a id="tenorquant-types-productstate"></a>

### ProductState

No additional description in the package source.

```typescript
export interface ProductState {
  readonly schema_version: number;
  readonly alive: boolean;
  readonly exercised: boolean;
  readonly exercise_date?: Date | null;
  readonly knocked_in: boolean;
  readonly paid_to_date: number;
  readonly accumulated_units: number;
  readonly registers?: Record<string, number>;
}
```

<a id="tenorquant-types-rangeaccrualperiod"></a>

### RangeAccrualPeriod

No additional description in the package source.

```typescript
export interface RangeAccrualPeriod {
  readonly observation_dates: Date[];
  readonly payment_date: Date;
  readonly year_fraction: number;
}
```

<a id="tenorquant-types-rollconventionvariant1"></a>

### RollConventionVariant1

No additional description in the package source.

```typescript
export interface RollConventionVariant1 {
  readonly day: number;
}
```

<a id="tenorquant-types-rollconvention"></a>

### RollConvention

No additional description in the package source.

```typescript
export type RollConvention = "none" | RollConventionVariant1 | "effective_day" | "end_of_month" | "imm";
```

<a id="tenorquant-types-spreadhandling"></a>

### SpreadHandling

No additional description in the package source.

```typescript
export type SpreadHandling = "none" | "isda_compounding" | "flat_compounding";
```

<a id="tenorquant-types-stmtlet"></a>

### StmtLet

No additional description in the package source.

```typescript
export interface StmtLet {
  readonly stmt: "let";
  readonly name: string;
  readonly value: Expr;
}
```

<a id="tenorquant-types-stmtsetstate"></a>

### StmtSetState

No additional description in the package source.

```typescript
export interface StmtSetState {
  readonly stmt: "set_state";
  readonly name: string;
  readonly value: Expr;
}
```

<a id="tenorquant-types-stmtpay"></a>

### StmtPay

No additional description in the package source.

```typescript
export interface StmtPay {
  readonly stmt: "pay";
  readonly amount: Expr;
  readonly currency: Currency;
  readonly payment_date: Date;
}
```

<a id="tenorquant-types-stmtif"></a>

### StmtIf

No additional description in the package source.

```typescript
export interface StmtIf {
  readonly stmt: "if";
  readonly cond: Cond;
  readonly then_body: Stmt[];
  readonly else_body?: Stmt[];
}
```

<a id="tenorquant-types-stmtterminate"></a>

### StmtTerminate

No additional description in the package source.

```typescript
export interface StmtTerminate {
  readonly stmt: "terminate";
}
```

<a id="tenorquant-types-stmt"></a>

### Stmt

No additional description in the package source.

```typescript
export type Stmt = StmtLet | StmtSetState | StmtPay | StmtIf | StmtTerminate;
```

<a id="tenorquant-types-strategyindexspec"></a>

### StrategyIndexSpec

No additional description in the package source.

```typescript
export interface StrategyIndexSpec {
  readonly schema_version: number;
  readonly index_id: string;
  readonly name: string;
  readonly currency: Currency;
  readonly base_level: number;
  readonly target_volatility: number;
  readonly vol_window_days: number;
  readonly annualisation_factor: number;
  readonly execution_lag_days: number;
  readonly max_leverage: number;
  readonly initial_exposure: number;
  readonly no_trade_band: number;
  readonly annual_fee_rate: number;
}
```

<a id="tenorquant-types-strongid"></a>

### StrongId

No additional description in the package source.

```typescript
export type StrongId = string;
```

<a id="tenorquant-types-structuredtemplate"></a>

### StructuredTemplate

No additional description in the package source.

```typescript
export interface StructuredTemplate {
  readonly schema_version: number;
  readonly trade_id: string;
  readonly product_category: string;
  readonly setup: PricingSetup;
  readonly state?: ProductState | null;
  readonly spec: StructuredTemplateSpec;
}
```

<a id="tenorquant-types-structuredtemplatespecbermudanswaption"></a>

### StructuredTemplateSpecBermudanSwaption

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecBermudanSwaption {
  readonly type: "bermudan_swaption";
  readonly currency: Currency;
  readonly is_payer: boolean;
  readonly notional: number;
  readonly fixed_rate: number;
  readonly start_date: Date;
  readonly payment_dates: Date[];
  readonly accruals: number[];
  readonly exercise_dates: Date[];
}
```

<a id="tenorquant-types-structuredtemplatespeccallablebond"></a>

### StructuredTemplateSpecCallableBond

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecCallableBond {
  readonly type: "callable_bond";
  readonly currency: Currency;
  readonly face_amount: number;
  readonly coupon_rate: number;
  readonly payment_dates: Date[];
  readonly accruals: number[];
  readonly call_schedule: [Date, number][];
}
```

<a id="tenorquant-types-structuredtemplatespecrangeaccrual"></a>

### StructuredTemplateSpecRangeAccrual

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecRangeAccrual {
  readonly type: "range_accrual";
  readonly currency: Currency;
  readonly notional: number;
  readonly max_coupon_rate: number;
  readonly primary_corridor: [string, number, number];
  readonly secondary_corridor?: [string, number, number] | null;
  readonly periods: RangeAccrualPeriod[];
}
```

<a id="tenorquant-types-structuredtemplatespecsnowball"></a>

### StructuredTemplateSpecSnowball

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecSnowball {
  readonly type: "snowball";
  readonly currency: Currency;
  readonly notional: number;
  readonly rate_observable: string;
  readonly initial_coupon: number;
  readonly gearing: number;
  readonly schedule: [Date, Date, number, number][];
}
```

<a id="tenorquant-types-structuredtemplatespectargetredemptionnote"></a>

### StructuredTemplateSpecTargetRedemptionNote

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecTargetRedemptionNote {
  readonly type: "target_redemption_note";
  readonly currency: Currency;
  readonly notional: number;
  readonly rate_observable: string;
  readonly strike_rate: number;
  readonly gearing: number;
  readonly target_coupon_amount: number;
  readonly include_principal_redemption: boolean;
  readonly schedule: [Date, Date, number][];
}
```

<a id="tenorquant-types-structuredtemplatespecfxbarrieroption"></a>

### StructuredTemplateSpecFxBarrierOption

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecFxBarrierOption {
  readonly type: "fx_barrier_option";
  readonly pair: string;
  readonly option_type: OptionType;
  readonly strike: number;
  readonly base_notional: number;
  readonly expiry_date: Date;
  readonly barrier: BarrierSpec;
}
```

<a id="tenorquant-types-structuredtemplatespecfxtouchoption"></a>

### StructuredTemplateSpecFxTouchOption

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecFxTouchOption {
  readonly type: "fx_touch_option";
  readonly pair: string;
  readonly touch_kind: FxTouchKind;
  readonly payout: number;
  readonly expiry_date: Date;
}
```

<a id="tenorquant-types-structuredtemplatespecdualcurrencyinvestment"></a>

### StructuredTemplateSpecDualCurrencyInvestment

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecDualCurrencyInvestment {
  readonly type: "dual_currency_investment";
  readonly pair: string;
  readonly principal_quote: number;
  readonly enhanced_coupon_rate: number;
  readonly accrual_fraction: number;
  readonly conversion_strike: number;
  readonly start_date: Date;
  readonly expiry_date: Date;
  readonly delivery_date: Date;
  readonly volatility_override?: number | null;
}
```

<a id="tenorquant-types-structuredtemplatespecfxaccumulator"></a>

### StructuredTemplateSpecFxAccumulator

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecFxAccumulator {
  readonly type: "fx_accumulator";
  readonly fx_observable: string;
  readonly settlement_currency: Currency;
  readonly base_notional: number;
  readonly forward_strike: number;
  readonly downside_gearing: number;
  readonly knock_out_barrier: number;
  readonly schedule: [Date, Date][];
}
```

<a id="tenorquant-types-structuredtemplatespecfxtarf"></a>

### StructuredTemplateSpecFxTarf

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecFxTarf {
  readonly type: "fx_tarf";
  readonly fx_observable: string;
  readonly settlement_currency: Currency;
  readonly base_notional: number;
  readonly strike: number;
  readonly downside_gearing: number;
  readonly target_profit: number;
  readonly exact_cap: boolean;
  readonly schedule: [Date, Date][];
}
```

<a id="tenorquant-types-structuredtemplatespecfxpivot"></a>

### StructuredTemplateSpecFxPivot

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecFxPivot {
  readonly type: "fx_pivot";
  readonly fx_observable: string;
  readonly settlement_currency: Currency;
  readonly base_notional: number;
  readonly lower_strike: number;
  readonly pivot: number;
  readonly upper_strike: number;
  readonly target_profit: number;
  readonly schedule: [Date, Date][];
}
```

<a id="tenorquant-types-structuredtemplatespecfxkiko"></a>

### StructuredTemplateSpecFxKiko

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecFxKiko {
  readonly type: "fx_kiko";
  readonly fx_observable: string;
  readonly settlement_currency: Currency;
  readonly base_notional: number;
  readonly strike: number;
  readonly knock_in_lower: number;
  readonly knock_out_upper: number;
  readonly is_forward_payoff: boolean;
  readonly observation_dates: Date[];
  readonly delivery_date: Date;
}
```

<a id="tenorquant-types-structuredtemplatespeccreditlinkednote"></a>

### StructuredTemplateSpecCreditLinkedNote

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecCreditLinkedNote {
  readonly type: "credit_linked_note";
  readonly reference_credit: CreditKeyTemplateSpec;
  readonly reference_recovery: number;
  readonly issuer_credit?: [CreditKeyTemplateSpec, number] | null;
  readonly notional: number;
  readonly coupon_or_spread: number;
  readonly is_floating_spread: boolean;
  readonly schedule_dates: Date[];
}
```

<a id="tenorquant-types-structuredtemplatespecnthtodefaultbasket"></a>

### StructuredTemplateSpecNthToDefaultBasket

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecNthToDefaultBasket {
  readonly type: "nth_to_default_basket";
  readonly basket_id: string;
  readonly constituents: CopulaConstituentSpec[];
  readonly k: number;
  readonly correlation: number;
  readonly notional: number;
  readonly coupon: number;
  readonly currency: Currency;
  readonly schedule_dates: Date[];
  readonly is_protection_buyer: boolean;
}
```

<a id="tenorquant-types-structuredtemplatespeccdsindextranche"></a>

### StructuredTemplateSpecCdsIndexTranche

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecCdsIndexTranche {
  readonly type: "cds_index_tranche";
  readonly index_name: string;
  readonly constituents: CopulaConstituentSpec[];
  readonly attach: number;
  readonly detach: number;
  readonly notional: number;
  readonly running_coupon: number;
  readonly upfront_fee_fraction: number;
  readonly compound_correlation: number;
  readonly currency: Currency;
  readonly schedule_dates: Date[];
  readonly is_protection_buyer: boolean;
}
```

<a id="tenorquant-types-structuredtemplatespecpayoffdsl"></a>

### StructuredTemplateSpecPayoffDsl

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecPayoffDsl {
  readonly type: "payoff_dsl";
  readonly script: string;
}
```

<a id="tenorquant-types-structuredtemplatespecpayoffast"></a>

### StructuredTemplateSpecPayoffAst

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecPayoffAst {
  readonly type: "payoff_ast";
  readonly payoff: Payoff;
}
```

<a id="tenorquant-types-structuredtemplatespecequityautocallable"></a>

### StructuredTemplateSpecEquityAutocallable

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecEquityAutocallable {
  readonly type: "equity_autocallable";
  readonly currency: Currency;
  readonly notional: number;
  readonly initial_spot: number;
  readonly observation_dates: Date[];
  readonly autocall_barrier_ratios: number[];
  readonly coupon_barrier_ratio: number;
  readonly periodic_coupon: number;
  readonly memory_coupon: boolean;
  readonly put_knock_in_ratio: number;
  readonly put_strike_ratio: number;
  readonly smoothing_width_ratio?: number;
}
```

<a id="tenorquant-types-structuredtemplatespeccommoditylinkednote"></a>

### StructuredTemplateSpecCommodityLinkedNote

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecCommodityLinkedNote {
  readonly type: "commodity_linked_note";
  readonly index: StrongId;
  readonly currency: Currency;
  readonly contract_month: ContractMonth;
  readonly maturity_date: Date;
  readonly notional: number;
  readonly redemption_floor_pct: number;
  readonly participation: number;
  readonly reference_price: number;
  readonly call_strike_pct: number;
  readonly cap_strike_pct?: number | null;
  readonly volatility: number;
}
```

<a id="tenorquant-types-structuredtemplatespecstrategylinkednote"></a>

### StructuredTemplateSpecStrategyLinkedNote

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecStrategyLinkedNote {
  readonly type: "strategy_linked_note";
  readonly currency: Currency;
  readonly notional: number;
  readonly redemption_floor_pct: number;
  readonly participation: number;
  readonly strike_ratio: number;
  readonly maturity_date: Date;
  readonly target_volatility: number;
  readonly annual_fee_rate: number;
}
```

<a id="tenorquant-types-structuredtemplatespecquantooption"></a>

### StructuredTemplateSpecQuantoOption

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecQuantoOption {
  readonly type: "quanto_option";
  readonly underlying: StrongId;
  readonly fx_pair: string;
  readonly option_type: OptionType;
  readonly strike_foreign: number;
  readonly quanto_multiplier: number;
  readonly expiry_date: Date;
  readonly sigma_asset: number;
  readonly sigma_fx: number;
  readonly rho_asset_fx: number;
  readonly dividend_yield?: number;
  readonly long?: boolean;
}
```

<a id="tenorquant-types-structuredtemplatespeccompositeoption"></a>

### StructuredTemplateSpecCompositeOption

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecCompositeOption {
  readonly type: "composite_option";
  readonly underlying: StrongId;
  readonly fx_pair: string;
  readonly option_type: OptionType;
  readonly strike_domestic: number;
  readonly notional_units: number;
  readonly expiry_date: Date;
  readonly sigma_asset: number;
  readonly sigma_fx: number;
  readonly rho_asset_fx: number;
  readonly dividend_yield?: number;
  readonly long?: boolean;
}
```

<a id="tenorquant-types-structuredtemplatespeccallableprdc"></a>

### StructuredTemplateSpecCallablePrdc

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecCallablePrdc {
  readonly type: "callable_prdc";
  readonly pair: string;
  readonly notional: number;
  readonly initial_fx: number;
  readonly foreign_gearing: number;
  readonly domestic_deduction: number;
  readonly coupon_cap?: number | null;
  readonly coupon_dates: Date[];
  readonly accruals: number[];
  readonly callable_from_index?: number | null;
  readonly tarn_cap?: number | null;
}
```

<a id="tenorquant-types-structuredtemplatespecconvertiblebond"></a>

### StructuredTemplateSpecConvertibleBond

No additional description in the package source.

```typescript
export interface StructuredTemplateSpecConvertibleBond {
  readonly type: "convertible_bond";
  readonly underlying: StrongId;
  readonly currency: Currency;
  readonly issuer_credit?: [CreditKeyTemplateSpec, number] | null;
  readonly credit_spread?: number;
  readonly face_amount: number;
  readonly conversion_ratio: number;
  readonly maturity_date: Date;
  readonly coupon_schedule: [Date, number][];
  readonly call_put_events?: ConvertibleCallPutEvent[];
  readonly american_conversion?: boolean;
  readonly volatility: number;
  readonly dividend_yield?: number;
  readonly lattice_steps: number;
}
```

<a id="tenorquant-types-structuredtemplatespec"></a>

### StructuredTemplateSpec

No additional description in the package source.

```typescript
export type StructuredTemplateSpec = StructuredTemplateSpecBermudanSwaption | StructuredTemplateSpecCallableBond | StructuredTemplateSpecRangeAccrual | StructuredTemplateSpecSnowball | StructuredTemplateSpecTargetRedemptionNote | StructuredTemplateSpecFxBarrierOption | StructuredTemplateSpecFxTouchOption | StructuredTemplateSpecDualCurrencyInvestment | StructuredTemplateSpecFxAccumulator | StructuredTemplateSpecFxTarf | StructuredTemplateSpecFxPivot | StructuredTemplateSpecFxKiko | StructuredTemplateSpecCreditLinkedNote | StructuredTemplateSpecNthToDefaultBasket | StructuredTemplateSpecCdsIndexTranche | StructuredTemplateSpecPayoffDsl | StructuredTemplateSpecPayoffAst | StructuredTemplateSpecEquityAutocallable | StructuredTemplateSpecCommodityLinkedNote | StructuredTemplateSpecStrategyLinkedNote | StructuredTemplateSpecQuantoOption | StructuredTemplateSpecCompositeOption | StructuredTemplateSpecCallablePrdc | StructuredTemplateSpecConvertibleBond;
```

<a id="tenorquant-types-stubconvention"></a>

### StubConvention

No additional description in the package source.

```typescript
export type StubConvention = "none" | "short" | "long";
```

<a id="tenorquant-types-swaptionsettlementphysical"></a>

### SwaptionSettlementPhysical

No additional description in the package source.

```typescript
export interface SwaptionSettlementPhysical {
  readonly type: "physical";
}
```

<a id="tenorquant-types-swaptionsettlementcollateralizedcashprice"></a>

### SwaptionSettlementCollateralizedCashPrice

No additional description in the package source.

```typescript
export interface SwaptionSettlementCollateralizedCashPrice {
  readonly type: "collateralized_cash_price";
  readonly settlement_lag_days: number;
}
```

<a id="tenorquant-types-swaptionsettlementparyieldcurve"></a>

### SwaptionSettlementParYieldCurve

No additional description in the package source.

```typescript
export interface SwaptionSettlementParYieldCurve {
  readonly type: "par_yield_curve";
  readonly settlement_lag_days: number;
}
```

<a id="tenorquant-types-swaptionsettlement"></a>

### SwaptionSettlement

No additional description in the package source.

```typescript
export type SwaptionSettlement = SwaptionSettlementPhysical | SwaptionSettlementCollateralizedCashPrice | SwaptionSettlementParYieldCurve;
```

<a id="tenorquant-types-tradeenvelope"></a>

### TradeEnvelope

No additional description in the package source.

```typescript
export interface TradeEnvelope {
  readonly schema_version: number;
  readonly trade_id: string;
  readonly quantity: number;
  readonly conversion_pair?: string | null;
  readonly metadata?: TradeMetadataSpec;
  readonly valuation_policy?: ValuationPolicySpec | null;
  readonly convention_overrides?: ConventionOverridesSpec | null;
  readonly payload: TradePayloadSpec;
}
```

<a id="tenorquant-types-trademetadataspec"></a>

### TradeMetadataSpec

No additional description in the package source.

```typescript
export interface TradeMetadataSpec {
  readonly desk?: string | null;
  readonly strategy?: string | null;
  readonly counterparty?: string | null;
  readonly csa?: string | null;
}
```

<a id="tenorquant-types-tradepayloadspecois"></a>

### TradePayloadSpecOis

No additional description in the package source.

```typescript
export interface TradePayloadSpecOis {
  readonly type: "ois";
  readonly convention: string;
  readonly tenor: string;
  readonly notional: number;
  readonly fixed_rate?: number | null;
  readonly pay_fixed: boolean;
  readonly trade_date?: Date | null;
  readonly clearing_profile?: string | null;
}
```

<a id="tenorquant-types-tradepayloadspecfra"></a>

### TradePayloadSpecFra

No additional description in the package source.

```typescript
export interface TradePayloadSpecFra {
  readonly type: "fra";
  readonly convention: string;
  readonly start_tenor: string;
  readonly length_tenor: string;
  readonly notional: number;
  readonly fixed_rate?: number | null;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecfixedbond"></a>

### TradePayloadSpecFixedBond

No additional description in the package source.

```typescript
export interface TradePayloadSpecFixedBond {
  readonly type: "fixed_bond";
  readonly currency: string;
  readonly issue_date: Date;
  readonly maturity_date: Date;
  readonly coupon_rate: number;
  readonly notional: number;
  readonly frequency: Frequency;
  readonly day_count: DayCount;
}
```

<a id="tenorquant-types-tradepayloadspecfxforward"></a>

### TradePayloadSpecFxForward

No additional description in the package source.

```typescript
export interface TradePayloadSpecFxForward {
  readonly type: "fx_forward";
  readonly pair: string;
  readonly settlement_or_tenor: string;
  readonly base_notional: number;
  readonly fixed_forward?: number | null;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecfxswap"></a>

### TradePayloadSpecFxSwap

No additional description in the package source.

```typescript
export interface TradePayloadSpecFxSwap {
  readonly type: "fx_swap";
  readonly pair: string;
  readonly near_tenor: string;
  readonly far_tenor: string;
  readonly base_notional: number;
  readonly near_rate?: number | null;
  readonly far_rate?: number | null;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspeccrosscurrencyswap"></a>

### TradePayloadSpecCrossCurrencySwap

No additional description in the package source.

```typescript
export interface TradePayloadSpecCrossCurrencySwap {
  readonly type: "cross_currency_swap";
  readonly base_ois_convention: string;
  readonly quote_ois_convention: string;
  readonly tenor: string;
  readonly base_notional: number;
  readonly base_spread?: number | null;
  readonly initial_fx_rate?: number | null;
  readonly pay_base: boolean;
  readonly clearing_profile: string;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecstandardcds"></a>

### TradePayloadSpecStandardCds

No additional description in the package source.

```typescript
export interface TradePayloadSpecStandardCds {
  readonly type: "standard_cds";
  readonly credit_id: string;
  readonly maturity_or_tenor: string;
  readonly notional: number;
  readonly coupon: number;
  readonly recovery_rate: number;
  readonly protection_buyer: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecswaption"></a>

### TradePayloadSpecSwaption

No additional description in the package source.

```typescript
export interface TradePayloadSpecSwaption {
  readonly type: "swaption";
  readonly convention: string;
  readonly expiry_tenor: string;
  readonly swap_tenor: string;
  readonly notional: number;
  readonly strike?: number | null;
  readonly payer: boolean;
  readonly long: boolean;
  readonly settlement: SwaptionSettlement;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecfxoption"></a>

### TradePayloadSpecFxOption

No additional description in the package source.

```typescript
export interface TradePayloadSpecFxOption {
  readonly type: "fx_option";
  readonly pair: string;
  readonly expiry_or_tenor: string;
  readonly strike: number;
  readonly base_notional: number;
  readonly call: boolean;
  readonly settlement_currency?: string | null;
  readonly volatility?: number | null;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecindexforward"></a>

### TradePayloadSpecIndexForward

No additional description in the package source.

```typescript
export interface TradePayloadSpecIndexForward {
  readonly type: "index_forward";
  readonly index: string;
  readonly expiry_or_tenor: string;
  readonly strike: number;
  readonly multiplier: number;
  readonly long: boolean;
  readonly settlement_date?: Date | null;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecindexfuture"></a>

### TradePayloadSpecIndexFuture

No additional description in the package source.

```typescript
export interface TradePayloadSpecIndexFuture {
  readonly type: "index_future";
  readonly contract_id: string;
  readonly expiry_or_month: string;
  readonly quoted_price: number;
  readonly contracts: number;
  readonly long: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecindexoption"></a>

### TradePayloadSpecIndexOption

No additional description in the package source.

```typescript
export interface TradePayloadSpecIndexOption {
  readonly type: "index_option";
  readonly contract_id: string;
  readonly expiry_or_month: string;
  readonly strike: number;
  readonly call: boolean;
  readonly contracts: number;
  readonly long: boolean;
  readonly volatility?: number | null;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecstructured"></a>

### TradePayloadSpecStructured

No additional description in the package source.

```typescript
export interface TradePayloadSpecStructured {
  readonly type: "structured";
  readonly template: StructuredTemplate;
  readonly models?: ModelTemplate[];
}
```

<a id="tenorquant-types-tradepayloadspecdeposit"></a>

### TradePayloadSpecDeposit

No additional description in the package source.

```typescript
export interface TradePayloadSpecDeposit {
  readonly type: "deposit";
  readonly convention: string;
  readonly tenor: string;
  readonly notional: number;
  readonly rate?: number | null;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecbill"></a>

### TradePayloadSpecBill

No additional description in the package source.

```typescript
export interface TradePayloadSpecBill {
  readonly type: "bill";
  readonly currency: string;
  readonly settlement_date: Date;
  readonly maturity_date: Date;
  readonly notional: number;
  readonly day_count: DayCount;
}
```

<a id="tenorquant-types-tradepayloadspecfrn"></a>

### TradePayloadSpecFrn

No additional description in the package source.

```typescript
export interface TradePayloadSpecFrn {
  readonly type: "frn";
  readonly convention: string;
  readonly issue_date: Date;
  readonly maturity_date: Date;
  readonly quoted_margin: number;
  readonly notional: number;
  readonly frequency: Frequency;
}
```

<a id="tenorquant-types-tradepayloadspecriskybond"></a>

### TradePayloadSpecRiskyBond

No additional description in the package source.

```typescript
export interface TradePayloadSpecRiskyBond {
  readonly type: "risky_bond";
  readonly credit_id: string;
  readonly issue_date: Date;
  readonly maturity_date: Date;
  readonly coupon_rate: number;
  readonly notional: number;
  readonly recovery_rate: number;
}
```

<a id="tenorquant-types-tradepayloadspeccapfloor"></a>

### TradePayloadSpecCapFloor

No additional description in the package source.

```typescript
export interface TradePayloadSpecCapFloor {
  readonly type: "cap_floor";
  readonly convention: string;
  readonly tenor: string;
  readonly notional: number;
  readonly cap_strike?: number | null;
  readonly floor_strike?: number | null;
  readonly long: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspeccmsswap"></a>

### TradePayloadSpecCmsSwap

No additional description in the package source.

```typescript
export interface TradePayloadSpecCmsSwap {
  readonly type: "cms_swap";
  readonly convention: string;
  readonly swap_tenor: string;
  readonly cms_swap_tenor: string;
  readonly notional: number;
  readonly fixed_rate?: number | null;
  readonly pay_cms: boolean;
  readonly replication?: CmsReplicationConfig | null;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecfxdigital"></a>

### TradePayloadSpecFxDigital

No additional description in the package source.

```typescript
export interface TradePayloadSpecFxDigital {
  readonly type: "fx_digital";
  readonly pair: string;
  readonly expiry_or_tenor: string;
  readonly strike: number;
  readonly payout: number;
  readonly call: boolean;
  readonly cash_or_nothing: boolean;
  readonly call_spread_width?: number | null;
  readonly settlement_currency?: string | null;
  readonly volatility?: number | null;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspeciborswap"></a>

### TradePayloadSpecIborSwap

No additional description in the package source.

```typescript
export interface TradePayloadSpecIborSwap {
  readonly type: "ibor_swap";
  readonly convention: string;
  readonly second_convention?: string | null;
  readonly tenor: string;
  readonly notional: number;
  readonly fixed_or_spread?: number | null;
  readonly pay_first: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecstirfuture"></a>

### TradePayloadSpecStirFuture

No additional description in the package source.

```typescript
export interface TradePayloadSpecStirFuture {
  readonly type: "stir_future";
  readonly convention: string;
  readonly start_tenor: string;
  readonly length_tenor: string;
  readonly quoted_price: number;
  readonly contracts: number;
  readonly contract_notional: number;
  readonly convexity_adjustment?: number;
  readonly long: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecbondfuture"></a>

### TradePayloadSpecBondFuture

No additional description in the package source.

```typescript
export interface TradePayloadSpecBondFuture {
  readonly type: "bond_future";
  readonly currency: string;
  readonly delivery_date: Date;
  readonly futures_price: number;
  readonly contracts: number;
  readonly contract_notional: number;
  readonly bond_issue_date: Date;
  readonly bond_maturity_date: Date;
  readonly bond_coupon_rate: number;
  readonly conversion_factor: number;
  readonly long: boolean;
}
```

<a id="tenorquant-types-tradepayloadspecbondassetswap"></a>

### TradePayloadSpecBondAssetSwap

No additional description in the package source.

```typescript
export interface TradePayloadSpecBondAssetSwap {
  readonly type: "bond_asset_swap";
  readonly currency: string;
  readonly issue_date: Date;
  readonly maturity_date: Date;
  readonly coupon_rate: number;
  readonly notional: number;
  readonly bond_clean_price: number;
  readonly spread?: number | null;
  readonly float_convention: string;
  readonly market_value_mode?: boolean;
}
```

<a id="tenorquant-types-tradepayloadspeczcinflationswap"></a>

### TradePayloadSpecZcInflationSwap

No additional description in the package source.

```typescript
export interface TradePayloadSpecZcInflationSwap {
  readonly type: "zc_inflation_swap";
  readonly cpi_index: string;
  readonly currency: string;
  readonly tenor: string;
  readonly notional: number;
  readonly fixed_rate?: number | null;
  readonly base_cpi: number;
  readonly observation_lag_months: number;
  readonly pay_fixed: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecyoyinflationswap"></a>

### TradePayloadSpecYoyInflationSwap

No additional description in the package source.

```typescript
export interface TradePayloadSpecYoyInflationSwap {
  readonly type: "yoy_inflation_swap";
  readonly cpi_index: string;
  readonly currency: string;
  readonly tenor: string;
  readonly notional: number;
  readonly fixed_rate?: number | null;
  readonly observation_lag_months: number;
  readonly pay_fixed: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecinflationlinkedbond"></a>

### TradePayloadSpecInflationLinkedBond

No additional description in the package source.

```typescript
export interface TradePayloadSpecInflationLinkedBond {
  readonly type: "inflation_linked_bond";
  readonly cpi_index: string;
  readonly currency: string;
  readonly issue_date: Date;
  readonly maturity_date: Date;
  readonly real_coupon_rate: number;
  readonly notional: number;
  readonly base_cpi: number;
  readonly observation_lag_months: number;
  readonly deflation_floor: boolean;
}
```

<a id="tenorquant-types-tradepayloadspecinflationcapfloor"></a>

### TradePayloadSpecInflationCapFloor

No additional description in the package source.

```typescript
export interface TradePayloadSpecInflationCapFloor {
  readonly type: "inflation_cap_floor";
  readonly cpi_index: string;
  readonly currency: string;
  readonly tenor: string;
  readonly notional: number;
  readonly strike: number;
  readonly is_cap: boolean;
  readonly is_yoy: boolean;
  readonly cpi_volatility: number;
  readonly base_cpi: number;
  readonly observation_lag_months: number;
  readonly long: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecfxndf"></a>

### TradePayloadSpecFxNdf

No additional description in the package source.

```typescript
export interface TradePayloadSpecFxNdf {
  readonly type: "fx_ndf";
  readonly pair: string;
  readonly fixing_index?: string | null;
  readonly settlement_or_tenor: string;
  readonly base_notional: number;
  readonly fixed_forward?: number | null;
  readonly long_base: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecmtmcrosscurrencyswap"></a>

### TradePayloadSpecMtmCrossCurrencySwap

No additional description in the package source.

```typescript
export interface TradePayloadSpecMtmCrossCurrencySwap {
  readonly type: "mtm_cross_currency_swap";
  readonly base_ois_convention: string;
  readonly quote_ois_convention: string;
  readonly tenor: string;
  readonly base_notional: number;
  readonly base_spread?: number | null;
  readonly pay_base: boolean;
  readonly clearing_profile: string;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspeccdsoption"></a>

### TradePayloadSpecCdsOption

No additional description in the package source.

```typescript
export interface TradePayloadSpecCdsOption {
  readonly type: "cds_option";
  readonly credit_id: string;
  readonly expiry_or_tenor: string;
  readonly cds_maturity_or_tenor: string;
  readonly notional: number;
  readonly strike_spread: number;
  readonly running_coupon: number;
  readonly recovery_rate: number;
  readonly spread_volatility: number;
  readonly payer: boolean;
  readonly front_end_protection: boolean;
  readonly long: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecequitytrs"></a>

### TradePayloadSpecEquityTrs

No additional description in the package source.

```typescript
export interface TradePayloadSpecEquityTrs {
  readonly type: "equity_trs";
  readonly underlying: string;
  readonly funding_convention: string;
  readonly tenor: string;
  readonly shares: number;
  readonly initial_price?: number | null;
  readonly funding_spread?: number | null;
  readonly dividend_pass_through: number;
  readonly receive_equity: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecdividendswap"></a>

### TradePayloadSpecDividendSwap

No additional description in the package source.

```typescript
export interface TradePayloadSpecDividendSwap {
  readonly type: "dividend_swap";
  readonly underlying: string;
  readonly start_date: Date;
  readonly maturity_date: Date;
  readonly multiplier: number;
  readonly dividend_strike?: number | null;
  readonly realised_dividends?: number;
  readonly long_dividends: boolean;
}
```

<a id="tenorquant-types-tradepayloadspecamericanstockoption"></a>

### TradePayloadSpecAmericanStockOption

No additional description in the package source.

```typescript
export interface TradePayloadSpecAmericanStockOption {
  readonly type: "american_stock_option";
  readonly underlying: string;
  readonly surface_contract_id?: string | null;
  readonly expiry_or_tenor: string;
  readonly strike: number;
  readonly call: boolean;
  readonly contracts: number;
  readonly multiplier: number;
  readonly flat_volatility?: number | null;
  readonly use_tree?: boolean;
  readonly tree_steps?: number | null;
  readonly pde_grid?: [number, number] | null;
  readonly long: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecvarianceswap"></a>

### TradePayloadSpecVarianceSwap

No additional description in the package source.

```typescript
export interface TradePayloadSpecVarianceSwap {
  readonly type: "variance_swap";
  readonly underlying: string;
  readonly surface_contract_id: string;
  readonly expiry_or_month: string;
  readonly strike_vol: number;
  readonly vega_notional: number;
  readonly is_volatility_swap?: boolean;
  readonly vol_of_vol?: number;
  readonly realised_variance?: number;
  readonly elapsed_days?: number;
  readonly total_days: number;
  readonly long_variance: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecdispersionswap"></a>

### TradePayloadSpecDispersionSwap

No additional description in the package source.

```typescript
export interface TradePayloadSpecDispersionSwap {
  readonly type: "dispersion_swap";
  readonly index_underlying: string;
  readonly index_surface_id: string;
  readonly expiry_or_month: string;
  readonly index_strike_vol: number;
  readonly constituents: [string, number, number, number][];
  readonly vega_notional: number;
  readonly long_dispersion: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspeccommodityforward"></a>

### TradePayloadSpecCommodityForward

No additional description in the package source.

```typescript
export interface TradePayloadSpecCommodityForward {
  readonly type: "commodity_forward";
  readonly index: string;
  readonly contract_month: string;
  readonly quantity: number;
  readonly strike: number;
  readonly contract_id?: string | null;
  readonly long: boolean;
}
```

<a id="tenorquant-types-tradepayloadspecaveragepriceswap"></a>

### TradePayloadSpecAveragePriceSwap

No additional description in the package source.

```typescript
export interface TradePayloadSpecAveragePriceSwap {
  readonly type: "average_price_swap";
  readonly index: string;
  readonly start_date: Date;
  readonly end_date: Date;
  readonly payment_date: Date;
  readonly quantity: number;
  readonly fixed_price: number;
  readonly pay_fixed: boolean;
}
```

<a id="tenorquant-types-tradepayloadspecaveragepriceoption"></a>

### TradePayloadSpecAveragePriceOption

No additional description in the package source.

```typescript
export interface TradePayloadSpecAveragePriceOption {
  readonly type: "average_price_option";
  readonly index: string;
  readonly start_date: Date;
  readonly end_date: Date;
  readonly payment_date: Date;
  readonly quantity: number;
  readonly strike: number;
  readonly call: boolean;
  readonly volatility: number;
  readonly past_fixing_count?: number;
  readonly past_running_sum?: number;
  readonly long: boolean;
}
```

<a id="tenorquant-types-tradepayloadspeccommodityspreadoption"></a>

### TradePayloadSpecCommoditySpreadOption

No additional description in the package source.

```typescript
export interface TradePayloadSpecCommoditySpreadOption {
  readonly type: "commodity_spread_option";
  readonly leg1_index: string;
  readonly leg1_month: string;
  readonly leg1_vol: number;
  readonly leg2_index: string;
  readonly leg2_month: string;
  readonly leg2_vol: number;
  readonly expiry_date: Date;
  readonly quantity: number;
  readonly strike: number;
  readonly correlation: number;
  readonly call: boolean;
  readonly use_exact_quadrature?: boolean;
  readonly long: boolean;
}
```

<a id="tenorquant-types-tradepayloadspeccommodityswing"></a>

### TradePayloadSpecCommoditySwing

No additional description in the package source.

```typescript
export interface TradePayloadSpecCommoditySwing {
  readonly type: "commodity_swing";
  readonly index: string;
  readonly contract_month: string;
  readonly maturity_date: Date;
  readonly strike: number;
  readonly volatility: number;
  readonly min_daily_quantity: number;
  readonly max_daily_quantity: number;
  readonly min_cumulative_quantity: number;
  readonly max_cumulative_quantity: number;
  readonly exercise_dates_count: number;
  readonly long: boolean;
}
```

<a id="tenorquant-types-tradepayloadspecquantocds"></a>

### TradePayloadSpecQuantoCds

No additional description in the package source.

```typescript
export interface TradePayloadSpecQuantoCds {
  readonly type: "quanto_cds";
  readonly credit_id: string;
  readonly settlement_currency: string;
  readonly maturity_or_tenor: string;
  readonly notional_settle_ccy: number;
  readonly running_coupon: number;
  readonly recovery_rate: number;
  readonly fx_jump_on_default: number;
  readonly protection_buyer: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspeccrossassetworstof"></a>

### TradePayloadSpecCrossAssetWorstOf

No additional description in the package source.

```typescript
export interface TradePayloadSpecCrossAssetWorstOf {
  readonly type: "cross_asset_worst_of";
  readonly currency: string;
  readonly notional: number;
  readonly maturity_date: Date;
  readonly redemption_floor_pct: number;
  readonly upside_participation: number;
  readonly strike_ratio: number;
  readonly legs: [string, number, number, number, number][];
  readonly correlation: number;
  readonly mc_paths?: number | null;
  readonly mc_seed?: number | null;
}
```

<a id="tenorquant-types-tradepayloadspeccreditindex"></a>

### TradePayloadSpecCreditIndex

No additional description in the package source.

```typescript
export interface TradePayloadSpecCreditIndex {
  readonly type: "credit_index";
  readonly family: string;
  readonly series: number;
  readonly version: number;
  readonly currency: string;
  readonly effective_date?: Date | null;
  readonly maturity_or_tenor: string;
  readonly notional: number;
  readonly coupon: number;
  readonly quoted_index_spread?: number | null;
  readonly constituents: [string, number, number][];
  readonly protection_buyer: boolean;
  readonly settles_accrual?: boolean;
  readonly pays_at_default_time?: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspeccreditassetswap"></a>

### TradePayloadSpecCreditAssetSwap

No additional description in the package source.

```typescript
export interface TradePayloadSpecCreditAssetSwap {
  readonly type: "credit_asset_swap";
  readonly credit_id: string;
  readonly issue_date: Date;
  readonly maturity_date: Date;
  readonly coupon_rate: number;
  readonly notional: number;
  readonly recovery_rate: number;
  readonly bond_clean_price?: number | null;
  readonly spread?: number | null;
  readonly float_convention: string;
  readonly frequency?: Frequency | null;
  readonly day_count?: DayCount | null;
  readonly market_value_mode?: boolean;
}
```

<a id="tenorquant-types-tradepayloadspeczerocouponswap"></a>

### TradePayloadSpecZeroCouponSwap

No additional description in the package source.

```typescript
export interface TradePayloadSpecZeroCouponSwap {
  readonly type: "zero_coupon_swap";
  readonly currency: string;
  readonly tenor_or_maturity: string;
  readonly effective_date?: Date | null;
  readonly notional: number;
  readonly fixed_rate?: number | null;
  readonly day_count: DayCount;
  readonly pay_fixed: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecbondrepo"></a>

### TradePayloadSpecBondRepo

No additional description in the package source.

```typescript
export interface TradePayloadSpecBondRepo {
  readonly type: "bond_repo";
  readonly currency: string;
  readonly bond_issue_date: Date;
  readonly bond_maturity_date: Date;
  readonly bond_coupon_rate: number;
  readonly bond_frequency: Frequency;
  readonly bond_day_count: DayCount;
  readonly notional: number;
  readonly start_date: Date;
  readonly end_date: Date;
  readonly repo_rate?: number | null;
  readonly haircut: number;
  readonly repo_day_count: DayCount;
  readonly reverse_repo: boolean;
}
```

<a id="tenorquant-types-tradepayloadspeccmscapfloor"></a>

### TradePayloadSpecCmsCapFloor

No additional description in the package source.

```typescript
export interface TradePayloadSpecCmsCapFloor {
  readonly type: "cms_cap_floor";
  readonly convention: string;
  readonly tenor: string;
  readonly cms_swap_tenor: string;
  readonly notional: number;
  readonly gearing?: number;
  readonly cap_strike?: number | null;
  readonly floor_strike?: number | null;
  readonly frequency?: Frequency | null;
  readonly day_count?: DayCount | null;
  readonly replication?: CmsReplicationConfig | null;
  readonly long: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspeccmsspreadoption"></a>

### TradePayloadSpecCmsSpreadOption

No additional description in the package source.

```typescript
export interface TradePayloadSpecCmsSpreadOption {
  readonly type: "cms_spread_option";
  readonly convention: string;
  readonly option_tenor: string;
  readonly cms_tenor_1: string;
  readonly weight_1?: number;
  readonly cms_tenor_2: string;
  readonly weight_2?: number;
  readonly notional: number;
  readonly strike: number;
  readonly correlation: number;
  readonly is_cap: boolean;
  readonly multi_period?: boolean;
  readonly use_lognormal_copula?: boolean;
  readonly vol_1_override?: number | null;
  readonly vol_2_override?: number | null;
  readonly replication?: CmsReplicationConfig | null;
  readonly long: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecstirfutureoption"></a>

### TradePayloadSpecStirFutureOption

No additional description in the package source.

```typescript
export interface TradePayloadSpecStirFutureOption {
  readonly type: "stir_future_option";
  readonly convention: string;
  readonly start_tenor: string;
  readonly length_tenor: string;
  readonly expiry_date?: Date | null;
  readonly price_strike: number;
  readonly call: boolean;
  readonly contracts: number;
  readonly point_value: number;
  readonly convexity_adjustment?: number;
  readonly futures_margined?: boolean;
  readonly normal_vol_override?: number | null;
  readonly long: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecbondfutureoption"></a>

### TradePayloadSpecBondFutureOption

No additional description in the package source.

```typescript
export interface TradePayloadSpecBondFutureOption {
  readonly type: "bond_future_option";
  readonly currency: string;
  readonly expiry_date: Date;
  readonly delivery_date: Date;
  readonly futures_price: number;
  readonly price_strike: number;
  readonly call: boolean;
  readonly contracts: number;
  readonly contract_notional: number;
  readonly bond_issue_date: Date;
  readonly bond_maturity_date: Date;
  readonly bond_coupon_rate: number;
  readonly conversion_factor: number;
  readonly price_volatility: number;
  readonly is_american?: boolean;
  readonly tree_steps?: number;
  readonly futures_margined?: boolean;
  readonly long: boolean;
}
```

<a id="tenorquant-types-tradepayloadspecfxdeposit"></a>

### TradePayloadSpecFxDeposit

No additional description in the package source.

```typescript
export interface TradePayloadSpecFxDeposit {
  readonly type: "fx_deposit";
  readonly currency: string;
  readonly start_date?: Date | null;
  readonly end_or_tenor: string;
  readonly notional: number;
  readonly rate?: number | null;
  readonly day_count: DayCount;
  readonly placer?: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecnondeliverableswap"></a>

### TradePayloadSpecNonDeliverableSwap

No additional description in the package source.

```typescript
export interface TradePayloadSpecNonDeliverableSwap {
  readonly type: "non_deliverable_swap";
  readonly pair: string;
  readonly base_ois_convention: string;
  readonly fixing_index?: string | null;
  readonly tenor: string;
  readonly base_notional: number;
  readonly fixed_rate?: number | null;
  readonly floating_spread?: number;
  readonly pay_fixed: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecequitylinkednote"></a>

### TradePayloadSpecEquityLinkedNote

No additional description in the package source.

```typescript
export interface TradePayloadSpecEquityLinkedNote {
  readonly type: "equity_linked_note";
  readonly underlying: string;
  readonly notional: number;
  readonly initial_spot?: number | null;
  readonly expiry_or_tenor: string;
  readonly fixed_coupon: number;
  readonly upside_strike_ratio: number;
  readonly participation: number;
  readonly upside_cap_return?: number | null;
  readonly downside_put_strike_ratio?: number | null;
  readonly volatility_override?: number | null;
  readonly dividend_yield?: number;
  readonly heston_params?: [number, number, number, number, number] | null;
  readonly cos_terms?: number | null;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecequityaccumulator"></a>

### TradePayloadSpecEquityAccumulator

No additional description in the package source.

```typescript
export interface TradePayloadSpecEquityAccumulator {
  readonly type: "equity_accumulator";
  readonly underlying: string;
  readonly shares_per_period: number;
  readonly accumulation_strike: number;
  readonly knock_out_barrier: number;
  readonly downside_gearing: number;
  readonly guaranteed_periods: number;
  readonly observation_times: number[];
  readonly smoothing_half_width: number;
  readonly volatility_override?: number | null;
  readonly dividend_yield?: number;
  readonly heston_params?: [number, number, number, number, number] | null;
  readonly mc_paths?: number;
  readonly mc_seed?: number;
  readonly long?: boolean;
}
```

<a id="tenorquant-types-tradepayloadspecequitybarrieroption"></a>

### TradePayloadSpecEquityBarrierOption

No additional description in the package source.

```typescript
export interface TradePayloadSpecEquityBarrierOption {
  readonly type: "equity_barrier_option";
  readonly underlying: string;
  readonly call: boolean;
  readonly strike: number;
  readonly multiplier: number;
  readonly expiry_or_tenor: string;
  readonly barrier_direction_up: boolean;
  readonly barrier_knock_in: boolean;
  readonly barrier_level: number;
  readonly upper_barrier_level?: number | null;
  readonly rebate?: number;
  readonly discrete_monitoring_count?: number | null;
  readonly volatility_override?: number | null;
  readonly dividend_yield?: number;
  readonly heston_params?: [number, number, number, number, number] | null;
  readonly use_mc?: boolean;
  readonly pde_space_steps?: number;
  readonly pde_time_steps?: number;
  readonly mc_paths?: number;
  readonly mc_seed?: number;
  readonly long?: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspecequitycliquet"></a>

### TradePayloadSpecEquityCliquet

No additional description in the package source.

```typescript
export interface TradePayloadSpecEquityCliquet {
  readonly type: "equity_cliquet";
  readonly underlying: string;
  readonly notional: number;
  readonly reset_times: number[];
  readonly local_floor: number;
  readonly local_cap: number;
  readonly global_floor: number;
  readonly global_cap?: number | null;
  readonly base_coupon?: number;
  readonly volatility_override?: number | null;
  readonly dividend_yield?: number;
  readonly heston_params?: [number, number, number, number, number] | null;
  readonly mc_paths?: number;
  readonly steps_per_period?: number;
  readonly mc_seed?: number;
  readonly long?: boolean;
}
```

<a id="tenorquant-types-tradepayloadspeccommodityfutureoption"></a>

### TradePayloadSpecCommodityFutureOption

No additional description in the package source.

```typescript
export interface TradePayloadSpecCommodityFutureOption {
  readonly type: "commodity_future_option";
  readonly index: string;
  readonly option_contract_id?: string | null;
  readonly contract_month: string;
  readonly strike: number;
  readonly call: boolean;
  readonly contracts: number;
  readonly lot_size_override?: number | null;
  readonly volatility: number;
  readonly is_american?: boolean;
  readonly use_tree?: boolean;
  readonly tree_steps?: number;
  readonly long: boolean;
}
```

<a id="tenorquant-types-tradepayloadspeccommoditycollar"></a>

### TradePayloadSpecCommodityCollar

No additional description in the package source.

```typescript
export interface TradePayloadSpecCommodityCollar {
  readonly type: "commodity_collar";
  readonly index: string;
  readonly contract_month: string;
  readonly quantity: number;
  readonly put_strike: number;
  readonly call_strike?: number | null;
  readonly sub_put_strike?: number | null;
  readonly vol_put: number;
  readonly vol_call: number;
  readonly vol_sub_put?: number | null;
  readonly producer_hedge?: boolean;
}
```

<a id="tenorquant-types-tradepayloadspeccommodityaccumulator"></a>

### TradePayloadSpecCommodityAccumulator

No additional description in the package source.

```typescript
export interface TradePayloadSpecCommodityAccumulator {
  readonly type: "commodity_accumulator";
  readonly index: string;
  readonly contract_month: string;
  readonly is_consumer_buy: boolean;
  readonly strike: number;
  readonly knock_out_barrier: number;
  readonly base_quantity_per_period: number;
  readonly gearing_ratio: number;
  readonly fixing_times: number[];
  readonly volatility: number;
  readonly smoothing_half_width?: number;
  readonly mc_paths?: number;
  readonly mc_seed?: number;
}
```

<a id="tenorquant-types-tradepayloadspecquantoforward"></a>

### TradePayloadSpecQuantoForward

No additional description in the package source.

```typescript
export interface TradePayloadSpecQuantoForward {
  readonly type: "quanto_forward";
  readonly underlying: string;
  readonly fx_pair: string;
  readonly expiry_or_tenor: string;
  readonly strike_foreign?: number | null;
  readonly quanto_multiplier: number;
  readonly sigma_asset: number;
  readonly sigma_fx: number;
  readonly rho_asset_fx: number;
  readonly dividend_yield?: number;
  readonly long?: boolean;
  readonly trade_date?: Date | null;
}
```

<a id="tenorquant-types-tradepayloadspeccontingentcds"></a>

### TradePayloadSpecContingentCds

No additional description in the package source.

```typescript
export interface TradePayloadSpecContingentCds {
  readonly type: "contingent_cds";
  readonly credit_id?: string | null;
  readonly currency: string;
  readonly notional: number;
  readonly initial_mtm: number;
  readonly mtm_normal_vol: number;
  readonly base_hazard: number;
  readonly hazard_vol: number;
  readonly rho_exposure_hazard: number;
  readonly recovery_rate: number;
  readonly maturity_years: number;
  readonly mc_steps?: number;
  readonly mc_paths?: number;
  readonly mc_seed?: number;
  readonly protection_buyer?: boolean;
}
```

<a id="tenorquant-types-tradepayloadspec"></a>

### TradePayloadSpec

No additional description in the package source.

```typescript
export type TradePayloadSpec = TradePayloadSpecOis | TradePayloadSpecFra | TradePayloadSpecFixedBond | TradePayloadSpecFxForward | TradePayloadSpecFxSwap | TradePayloadSpecCrossCurrencySwap | TradePayloadSpecStandardCds | TradePayloadSpecSwaption | TradePayloadSpecFxOption | TradePayloadSpecIndexForward | TradePayloadSpecIndexFuture | TradePayloadSpecIndexOption | TradePayloadSpecStructured | TradePayloadSpecDeposit | TradePayloadSpecBill | TradePayloadSpecFrn | TradePayloadSpecRiskyBond | TradePayloadSpecCapFloor | TradePayloadSpecCmsSwap | TradePayloadSpecFxDigital | TradePayloadSpecIborSwap | TradePayloadSpecStirFuture | TradePayloadSpecBondFuture | TradePayloadSpecBondAssetSwap | TradePayloadSpecZcInflationSwap | TradePayloadSpecYoyInflationSwap | TradePayloadSpecInflationLinkedBond | TradePayloadSpecInflationCapFloor | TradePayloadSpecFxNdf | TradePayloadSpecMtmCrossCurrencySwap | TradePayloadSpecCdsOption | TradePayloadSpecEquityTrs | TradePayloadSpecDividendSwap | TradePayloadSpecAmericanStockOption | TradePayloadSpecVarianceSwap | TradePayloadSpecDispersionSwap | TradePayloadSpecCommodityForward | TradePayloadSpecAveragePriceSwap | TradePayloadSpecAveragePriceOption | TradePayloadSpecCommoditySpreadOption | TradePayloadSpecCommoditySwing | TradePayloadSpecQuantoCds | TradePayloadSpecCrossAssetWorstOf | TradePayloadSpecCreditIndex | TradePayloadSpecCreditAssetSwap | TradePayloadSpecZeroCouponSwap | TradePayloadSpecBondRepo | TradePayloadSpecCmsCapFloor | TradePayloadSpecCmsSpreadOption | TradePayloadSpecStirFutureOption | TradePayloadSpecBondFutureOption | TradePayloadSpecFxDeposit | TradePayloadSpecNonDeliverableSwap | TradePayloadSpecEquityLinkedNote | TradePayloadSpecEquityAccumulator | TradePayloadSpecEquityBarrierOption | TradePayloadSpecEquityCliquet | TradePayloadSpecCommodityFutureOption | TradePayloadSpecCommodityCollar | TradePayloadSpecCommodityAccumulator | TradePayloadSpecQuantoForward | TradePayloadSpecContingentCds;
```

<a id="tenorquant-types-unaryop"></a>

### UnaryOp

No additional description in the package source.

```typescript
export type UnaryOp = "neg" | "abs" | "exp" | "ln" | "sqrt";
```

<a id="tenorquant-types-valuationpolicyspec"></a>

### ValuationPolicySpec

No additional description in the package source.

```typescript
export interface ValuationPolicySpec {
  readonly curve_framework?: CurveFrameworkMode;
  readonly discount_curve_id?: string | null;
  readonly collateral_currency?: string | null;
  readonly forecast_curve_id?: string | null;
  readonly second_forecast_curve_id?: string | null;
  readonly funding_mode?: FundingPolicyMode;
  readonly funding_spread?: number;
  readonly funding_curve_id?: string | null;
}
```

<a id="tenorquant-types-volatilitymodelnormal"></a>

### VolatilityModelNormal

No additional description in the package source.

```typescript
export interface VolatilityModelNormal {
  readonly type: "normal";
}
```

<a id="tenorquant-types-volatilitymodelblack76"></a>

### VolatilityModelBlack76

No additional description in the package source.

```typescript
export interface VolatilityModelBlack76 {
  readonly type: "black76";
}
```

<a id="tenorquant-types-volatilitymodelshiftedblack76"></a>

### VolatilityModelShiftedBlack76

No additional description in the package source.

```typescript
export interface VolatilityModelShiftedBlack76 {
  readonly type: "shifted_black76";
  readonly shift: number;
}
```

<a id="tenorquant-types-volatilitymodel"></a>

### VolatilityModel

No additional description in the package source.

```typescript
export type VolatilityModel = VolatilityModelNormal | VolatilityModelBlack76 | VolatilityModelShiftedBlack76;
```

<a id="tenorquant-types-zerocompoundingkind"></a>

### ZeroCompoundingKind

No additional description in the package source.

```typescript
export type ZeroCompoundingKind = "continuous" | "annual" | "semi_annual" | "simple";
```

<a id="tenorquant-types-validationissue"></a>

### ValidationIssue

No additional description in the package source.

```typescript
export interface ValidationIssue {
  readonly path: string;
  readonly message: string;
}
```

<a id="tenorquant-types-workerriskresponse"></a>

### WorkerRiskResponse

No additional description in the package source.

```typescript
export interface WorkerRiskResponse {
  readonly pv: number;
  readonly currency: string;
  readonly quoteKeys: string[];
  readonly delta: Float64Array;
  readonly gamma?: Float64Array;
  readonly reportText: string;
  readonly reportHtml: string;
}
```
