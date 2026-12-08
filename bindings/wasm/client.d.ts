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

export interface ReferenceCatalogueResponse {
  readonly version: string;
  readonly core: Record<string, unknown>;
  readonly rates: Record<string, unknown>;
  readonly fx: Record<string, unknown>;
  readonly credit: Record<string, unknown>;
  readonly equity: Record<string, unknown>;
  readonly commodity: Record<string, unknown>;
  readonly observables: Array<{ id: string; kind: string; currency: string | null }>;
}

export interface MarketInspectionResponse {
  readonly as_of: string;
  readonly quote_count: number;
  readonly fixing_count: number;
  readonly snapshot_hash: string;
  readonly stages: Array<{
    stage_name: string;
    iterations: number;
    max_abs_residual: number;
    residuals: Array<{ quote_key: string; residual: number }>;
  }>;
  readonly rate_curves: Array<{
    id: string;
    currency: string | null;
    kind: string;
    pillars: Array<{ date: string; years: number; value: number }>;
    points: Array<{
      date: string;
      years: number;
      discount_factor: number;
      zero_rate_cc: number;
      inst_forward: number;
    }>;
  }>;
  readonly xcs_curves: Array<Record<string, unknown>>;
  readonly credit_curves: Array<{
    id: string;
    entity: string;
    currency: string;
    points: Array<{ date: string; years: number; survival_prob: number; hazard_rate: number }>;
  }>;
  readonly fx_spots: Array<{
    pair: string;
    spot: number;
    forwards: Array<{ tenor: string; date: string; forward: number; points_pips: number }>;
  }>;
  readonly fx_vol_surfaces: Array<{
    pair: string;
    spot: number;
    slices: Array<{
      expiry: string;
      years: number;
      forward: number;
      points: Array<{ strike: number; log_moneyness: number; implied_vol: number; delta?: number }>;
    }>;
  }>;
  readonly swaption_cubes: Array<{
    convention: string;
    model: string;
    expiries: number[];
    swap_tenors: number[];
    atm_vols: number[][];
  }>;
  readonly caplet_surfaces: Array<{
    index: string;
    strike: number;
    points: Array<{ years: number; caplet_vol: number }>;
  }>;
  readonly equity_spots: Array<{
    index: string;
    spot: number;
    forwards: Array<{ tenor: string; date: string; forward: number }>;
  }>;
  readonly equity_surfaces: Array<{
    contract_id: string;
    underlying: string;
    spot: number;
    slices: Array<{
      expiry: string;
      years: number;
      forward: number;
      theta: number;
      rho: number;
      phi: number;
      points: Array<{
        strike: number;
        log_moneyness: number;
        implied_vol: number;
        total_variance: number;
      }>;
    }>;
  }>;
  readonly commodity_curves: Array<{
    index: string;
    pillars: Array<{ contract_month: string; expiry_date: string; price: number }>;
  }>;
  readonly cpi_curves: Array<{
    id: string;
    points: Array<{ date: string; cpi: number }>;
  }>;
  readonly diagnostics: string[];
  readonly report_text: string;
  readonly report_html: string;
}

export interface TradeDetailedPricingOptions {
  readonly model_override?: string;
  readonly engine_override?: string;
  readonly compute_gamma?: boolean;
  readonly compute_ladder?: boolean;
  readonly spot_shocks_pct?: number[];
  readonly vol_shocks_pts?: number[];
}

export interface TradeDetailedPricingResponse {
  readonly trade_id: string;
  readonly summary: string;
  readonly pv: number;
  readonly currency: string;
  readonly par_rate_or_spread: number | null;
  readonly accrued: number | null;
  readonly extra_metrics: Record<string, number | string | boolean | null>;
  readonly schedule: Array<Record<string, unknown>>;
  readonly model_comparison: Array<{
    model: string;
    engine: string;
    pv: number;
    diff_vs_primary: number;
  }>;
  readonly risk_summary: {
    rates_dv01: number;
    fx_delta: number;
    eq_cm_delta: number;
    vol_vega: number;
    cs01: number;
    jump_to_default: number;
  };
  readonly quote_deltas: Array<{ quote_key: string; delta_per_bp: number }>;
  readonly scenario_ladder: {
    row_label: string;
    col_label: string;
    row_shocks: number[];
    col_shocks: number[];
    pvs: number[][];
    pnl: number[][];
  } | null;
  readonly diagnostics: string[];
  readonly valuation_report_html: string;
  readonly risk_report_html: string;
}

export interface PreTradeEvaluationResponse {
  readonly reporting_currency: string;
  readonly candidate_summary: string;
  readonly standalone: Record<string, number>;
  readonly base_book: Record<string, number>;
  readonly post_trade: Record<string, number>;
  readonly marginal: Record<string, number>;
  readonly risk_based_bid_offer_charge: number;
  readonly hedge_ticket: {
    target: string;
    unhedged_l2_norm: number;
    residual_l2_norm: number;
    reduction_pct: number;
    total_transaction_cost: number;
    orders: Array<{
      instrument_id: string;
      raw_quantity: number;
      executable_quantity: number;
      bid_offer_cost: number;
      summary: string;
    }>;
    bookable_envelopes: TradeEnvelope[];
    bucket_comparison: Array<{
      quote_key: string;
      unhedged_delta: number;
      residual_delta: number;
    }>;
  };
}

export interface DetailedBookExplainResponse {
  readonly reporting_currency: string;
  readonly prev_as_of: string;
  readonly curr_as_of: string;
  readonly prev_total_pv: number;
  readonly curr_total_pv: number;
  readonly total_pnl: number;
  readonly carry: number;
  readonly cashflows: number;
  readonly first_order_explained: number;
  readonly second_order_gamma_pnl: number;
  readonly risk_explained: number;
  readonly unexplained: number;
  readonly attribution_ratio_pct: number;
  readonly waterfall: Array<{ step: string; amount: number; kind: string }>;
  readonly quote_contributions: Array<{
    quote_key: string;
    prev_quote: number | null;
    curr_quote: number | null;
    move_bp: number;
    first_order_pnl: number;
  }>;
  readonly applied_fixings: Array<{
    index: string;
    date: string;
    value: number;
    revised: boolean;
  }>;
  readonly trade_drilldown: Array<{
    trade_id: string;
    summary: string;
    desk: string | null;
    prev_pv: number;
    curr_pv: number;
    mtm_change: number;
  }>;
  readonly report_text: string;
  readonly report_html: string;
}

export interface DetailedBookRiskResponse {
  readonly as_of: string;
  readonly reporting_currency: string;
  readonly total_pv: number;
  readonly gross_pv: number;
  readonly trade_count: number;
  readonly summary_greeks: {
    rates_dv01: number;
    fx_delta_1pct: number;
    eq_commodity_delta_1pct: number;
    vol_vega_1pt: number;
    credit_cs01: number;
    jump_to_default: number;
  };
  readonly subtotals: {
    by_desk: Record<string, number>;
    by_strategy: Record<string, number>;
    by_currency: Record<string, number>;
    by_counterparty: Record<string, number>;
    by_csa: Record<string, number>;
  };
  readonly positions: Array<Record<string, unknown>>;
  readonly quote_deltas: Array<{ quote_key: string; asset_class?: string; delta_per_bp: number }>;
  readonly gamma_heatmap: {
    labels: string[];
    matrix: number[][];
  } | null;
  readonly scenarios: Array<Record<string, unknown>>;
  readonly var: {
    observations: number;
    historical_95: { var: number; es: number };
    historical_99: { var: number; es: number };
    parametric_95: { var: number; es: number };
    parametric_99: { var: number; es: number };
  };
  readonly pca: {
    factors: string[];
    total_1sigma_pnl: number;
    components: Array<{
      component: string;
      eigenvalue: number;
      explained_variance_ratio: number;
      cumulative_variance_ratio: number;
      book_exposure: number;
      pnl_1sigma: number;
      variance_share: number;
      loadings: number[];
    }>;
  } | null;
  readonly component_var: Array<{
    factor: string;
    delta_per_bp: number;
    component_var_99: number;
    incremental_var_99: number;
    standalone_var_99: number;
  }>;
  readonly backtest: {
    confidence: number;
    observations: number;
    exceptions: number;
    expected_exception_rate: number;
    observed_exception_rate: number;
    kupiec_lr_pof: number;
    kupiec_p_value: number;
    christoffersen_lr_ind: number;
    christoffersen_lr_cc: number;
    christoffersen_p_value_cc: number;
    traffic_light: string;
  } | null;
  readonly daily_pnl_series: number[];
  readonly valuation_report_html: string;
  readonly risk_report_html: string;
}

export interface DetailedBookXvaAndCapitalResponse {
  readonly as_of: string;
  readonly reporting_currency: string;
  readonly total_pv: number;
  readonly simm: {
    version_label: string;
    total_initial_margin: number;
    by_class: Record<string, number>;
    crif: Array<Record<string, unknown>>;
  };
  readonly saccr: {
    total_replacement_cost: number;
    total_pfe: number;
    total_ead: number;
    netting_sets: Array<{
      netting_set_id: string;
      trade_count: number;
      net_mtm: number;
      replacement_cost: number;
      aggregate_addon: number;
      multiplier: number;
      pfe: number;
      ead: number;
      addon_by_class: Record<string, number>;
    }>;
  };
  readonly frtb_sbm: {
    charge_low: number;
    charge_medium: number;
    charge_high: number;
    binding_scenario: string;
    binding_capital_charge: number;
    by_risk_class_medium: Record<string, number>;
  };
  readonly exposure: {
    initial_mtm: number;
    eepe_1y: number;
    profile: Array<{
      date: string;
      years: number;
      ee: number;
      ene: number;
      discounted_epe: number;
      pfe_95: number;
      pfe_99: number;
    }>;
  };
  readonly xva: {
    unilateral_cva: number;
    bilateral_cva: number;
    bilateral_dva: number;
    fca: number;
    fba: number;
    fva_asymmetric: number;
    colva: number;
    mva: number;
    kva: number;
    total_xva: number;
  };
  readonly wwr: {
    active: {
      slope_b: number;
      wwr_cva: number;
      independent_cva: number;
      wwr_multiplier: number;
      fitted_log_hazard_intercepts?: number[];
      model_survival_probabilities?: number[];
    } | null;
    sweep: Array<{
      slope_b: number;
      wwr_cva: number;
      independent_cva: number;
      wwr_multiplier: number;
    }>;
  };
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
  getReferenceCatalogue(): Promise<ReferenceCatalogueResponse>;
  importInteropTrade(
    format: 'envelope' | 'cdm' | 'fpml' | string,
    payload: Record<string, unknown> | string,
  ): Promise<TradeEnvelope>;
  inspectMarket(params: {
    quotes: QuotesWorkerInput;
    marketSpec: MarketSpec | string;
  }): Promise<MarketInspectionResponse>;
  priceTradeDetailed(params: {
    quotes: QuotesWorkerInput;
    marketSpec: MarketSpec | string;
    trade: TradeEnvelope | string;
    options?: TradeDetailedPricingOptions;
  }): Promise<TradeDetailedPricingResponse>;
  evaluatePreTrade(params: {
    quotes: QuotesWorkerInput;
    marketSpec: MarketSpec | string;
    book: BookEnvelope | string;
    candidateTrade: TradeEnvelope | string;
    options?: Record<string, unknown>;
  }): Promise<PreTradeEvaluationResponse>;
  explainBook(params: {
    prevQuotes: QuotesWorkerInput;
    currQuotes: QuotesWorkerInput;
    marketSpec: MarketSpec | string;
    book: BookEnvelope | string;
    options?: { reporting_currency?: string; second_order?: boolean };
  }): Promise<DetailedBookExplainResponse>;
  analyzeBookRisk(params: {
    quotes: QuotesWorkerInput;
    marketSpec: MarketSpec | string;
    book: BookEnvelope | string;
    options?: Record<string, unknown>;
  }): Promise<DetailedBookRiskResponse>;
  analyzeBookXvaAndCapital(params: {
    quotes: QuotesWorkerInput;
    marketSpec: MarketSpec | string;
    book: BookEnvelope | string;
    options?: Record<string, unknown>;
  }): Promise<DetailedBookXvaAndCapitalResponse>;
  terminate(): Promise<void>;
}
