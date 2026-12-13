import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:3M": 0.0435,
        "USD.SOFR.OIS:6M": 0.0422,
        "USD.SOFR.OIS:1Y": 0.0405,
        "USD.SOFR.OIS:2Y": 0.0390,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["3M", "6M", "1Y", "2Y"],
        }
    ],
)

dep = tq.Trade.from_payload(
    "DEP-3M",
    {
        "type": "deposit",
        "convention": "USD.SOFR.OIS",
        "tenor": "3M",
        "notional": 10_000_000.0,
        "rate": 0.0450,
    },
)
dep_val = dep.valuation(market)
dep_par = (dep_val.par_rate_or_spread or 0.0) * 100.0

bill = tq.Trade.from_payload(
    "TBILL-91D",
    {
        "type": "bill",
        "currency": "USD",
        "settlement_date": "2026-11-20",
        "maturity_date": "2027-02-19",
        "notional": 10_000_000.0,
        "day_count": "act_360",
    },
)
bill_val = bill.valuation(market)
clean_px = bill_val.pv / 100_000.0
tau = 91.0 / 360.0
disc_yld = ((100.0 - clean_px) / (100.0 * tau)) * 100.0
mm_yld = ((100.0 - clean_px) / (clean_px * tau)) * 100.0
bey = (bill_val.par_rate_or_spread or 0.0) * 100.0

repo = tq.Trade.from_payload(
    "REPO-3M-SPEC",
    {
        "type": "bond_repo",
        "currency": "USD",
        "bond_issue_date": "2025-11-15",
        "bond_maturity_date": "2030-11-15",
        "bond_coupon_rate": 0.0400,
        "bond_frequency": "semi_annual",
        "bond_day_count": "act_act_icma",
        "notional": 10_000_000.0,
        "start_date": "2026-11-20",
        "end_date": "2027-02-19",
        "repo_rate": 0.0395,
        "haircut": 0.02,
        "repo_day_count": "act_360",
        "reverse_repo": True,
    },
)
repo_val = repo.valuation(market)
gc_par = (repo_val.par_rate_or_spread or 0.0) * 100.0

print(f"3M Deposit   : PV {dep_val.pv:,.2f} USD | Par {dep_par:.4f}%")
print(
    f"91D T-Bill   : Price {clean_px:.4f} | Disc {disc_yld:.4f}% | "
    f"MM {mm_yld:.4f}% | BEY {bey:.4f}%"
)
print(
    f"Special Repo : PV {repo_val.pv:+,.2f} USD | "
    f"GC break-even {gc_par:.4f}%"
)
