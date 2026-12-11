import type {
  BookEnvelope,
  CrifDocument,
  HullWhiteWwrSpec,
  MarketSpec,
  ModelTemplate,
  StructuredTemplate,
  TradeEnvelope,
  ValidationIssue,
  WorkerRiskResponse,
} from './types.js';

export interface HullWhiteWwrResponse {
  readonly cva: number;
  readonly fitted_log_hazard_intercepts: number[];
  readonly model_survival_probabilities: number[];
}

export declare class ValidationError extends Error {
  readonly issues: ValidationIssue[];
  constructor(message: string, issues: ValidationIssue[]);
}

export interface FixingWorkerEntry {
  readonly index: string;
  readonly date: string;
  readonly value: number;
  readonly revised?: boolean;
}

export interface QuotesWorkerInput {
  readonly asOf?: string;
  readonly pairs?: Record<string, number> | Array<[string, number]>;
  readonly fixings?: FixingWorkerEntry[];
  readonly csv?: string;
  readonly snapshotJson?: string;
}

export interface BookValuationResponse {
  readonly totalPv: number;
  readonly currency: string;
  readonly positions: Array<{ tradeId: string; nativePv: number; pv: number }>;
  readonly reportText: string;
  readonly reportHtml: string;
}

export interface BookExplainResponse {
  readonly totalPnl: number;
  readonly carry: number;
  readonly unexplained: number;
  readonly reportText: string;
  readonly reportHtml: string;
}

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
