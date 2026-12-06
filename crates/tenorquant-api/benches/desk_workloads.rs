//! `D11` production desk workloads benchmark:
//! 1. Multi-stage G10 + XCS + CDS `SolverChain` calibration (`Market::calibrate`),
//! 2. 200-trade multi-currency `Book` valuation & analytical quote `Book::risk` (`Dual`),
//! 3. Path-dependent `AutocallableNote` Monte Carlo pricing,
//! 4. Hull–White (2012) Wrong-Way-Risk CVA (`compute_hull_white_wwr_cva`).

use std::hint::black_box;
use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};
use tenorquant_analytics::{HullWhiteWwrSpec, compute_hull_white_wwr_cva};
use tenorquant_api::{Book, RiskOptions, Trade, datasets};
use tenorquant_core::{Currency, Date, DayCount};
use tenorquant_equity::{AutocallableNote, EquityBlackScholesModel};
use tenorquant_market::ConstantCurve;
use tenorquant_pricing::ModelId;

fn build_200_trade_book() -> Option<Book> {
    let inception = Date::from_ymd(2026, 11, 20).ok()?;
    let mut trades = Vec::with_capacity(200);
    for idx in 0..80 {
        let rate = 0.036 + (idx as f64) * 0.0001;
        let tenor = match idx % 3 {
            0 => "1Y",
            1 => "2Y",
            _ => "5Y",
        };
        trades.push(
            Trade::ois(format!("USD-OIS-{idx}"), "USD.SOFR.OIS", tenor)
                .trade_date(inception)
                .notional(5_000_000.0)
                .fixed_rate(rate)
                .pay_fixed(idx % 2 == 0)
                .desk("RATES")
                .build()
                .ok()?,
        );
    }
    for idx in 0..60 {
        let rate = 0.022 + (idx as f64) * 0.00008;
        let tenor = if idx % 2 == 0 { "2Y" } else { "5Y" };
        trades.push(
            Trade::ois(format!("EUR-OIS-{idx}"), "EUR.ESTR.OIS", tenor)
                .trade_date(inception)
                .notional(4_000_000.0)
                .fixed_rate(rate)
                .pay_fixed(idx % 2 == 1)
                .desk("RATES")
                .build()
                .ok()?,
        );
    }
    for idx in 0..40 {
        trades.push(
            Trade::fx_forward(format!("EURUSD-FWD-{idx}"), "EURUSD", "6M")
                .trade_date(inception)
                .base_notional(2_000_000.0)
                .fixed_forward(1.080 + (idx as f64) * 0.0005)
                .desk("FX")
                .build()
                .ok()?,
        );
    }
    for idx in 0..20 {
        trades.push(
            Trade::standard_cds(
                format!("ACME-CDS-{idx}"),
                "ACME.SNRFOR.USD.XR14",
                "2031-12-20",
            )
            .trade_date(inception)
            .notional(3_000_000.0)
            .coupon(0.01)
            .protection_buyer(idx % 2 == 0)
            .desk("CREDIT")
            .build()
            .ok()?,
        );
    }
    Book::new(trades).ok()
}

fn bench_desk_workloads(c: &mut Criterion) {
    let Ok(quotes) = datasets::g10_cross_currency_quotes() else {
        return;
    };
    let Ok(market) = datasets::calibrate_g10_market(&quotes) else {
        return;
    };
    let Some(book_200) = build_200_trade_book() else {
        return;
    };
    let Ok(usd) = Currency::new("USD") else {
        return;
    };

    let mut group = c.benchmark_group("d11_desk_workloads");
    group.sample_size(20);

    group.bench_function("g10_4stage_solver_chain_calibrate", |b| {
        b.iter(|| datasets::calibrate_g10_market(black_box(&quotes)));
    });

    group.bench_function("book_200_trades_valuation", |b| {
        b.iter(|| book_200.valuation(black_box(&market), usd));
    });

    group.bench_function("book_200_trades_chain_delta_risk", |b| {
        b.iter(|| book_200.risk(black_box(&market), usd, RiskOptions::default()));
    });

    if let (Ok(val), Ok(mid)) = (Date::from_ymd(2026, 11, 20), ModelId::new("BENCH.SPX.BSM")) {
        let disc = Arc::new(ConstantCurve::new(val, 0.045, DayCount::Act365F));
        let carry = Arc::new(ConstantCurve::new(val, 0.015, DayCount::Act365F));
        if let Ok(bsm) = EquityBlackScholesModel::new(mid, 5_900.0, disc, carry, 0.18, Vec::new()) {
            let note = AutocallableNote {
                notional: 1_000_000.0,
                initial_spot: 5_900.0,
                observation_times: vec![0.25, 0.50, 0.75, 1.00],
                autocall_barrier_ratios: vec![1.02, 1.00, 0.98, 0.96],
                coupon_barrier_ratio: 0.75,
                periodic_coupon: 0.0225,
                memory_coupon: true,
                put_knock_in_ratio: 0.65,
                put_strike_ratio: 1.0,
                smoothing_width_ratio: 0.01,
            };
            group.bench_function("autocallable_qmc_1024_paths", |b| {
                b.iter(|| note.price_mc(black_box(&bsm), 1_024, 4, 42));
            });
        }
    }

    let wwr_spec = HullWhiteWwrSpec {
        times: vec![0.5, 1.0, 2.0, 3.0, 5.0],
        exposures: (0..256)
            .map(|p| {
                let scale = 0.2 + (p as f64) * 0.02;
                vec![
                    0.5 * scale,
                    0.9 * scale,
                    1.3 * scale,
                    1.5 * scale,
                    1.2 * scale,
                ]
            })
            .collect(),
        discount_factors: vec![0.98, 0.96, 0.92, 0.88, 0.81],
        market_survival_probabilities: vec![0.99, 0.98, 0.96, 0.94, 0.90],
        lgd: 0.60,
        wwr_slope_b: 0.35,
    };
    group.bench_function("hull_white_wwr_cva_256paths_5steps", |b| {
        b.iter(|| compute_hull_white_wwr_cva(black_box(&wwr_spec)));
    });

    group.finish();
}

criterion_group!(benches, bench_desk_workloads);
criterion_main!(benches);
