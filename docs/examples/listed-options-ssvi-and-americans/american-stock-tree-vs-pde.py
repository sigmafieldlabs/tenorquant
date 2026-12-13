import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:6M": 0.0425,
        "USD.SOFR.OIS:1Y": 0.0410,
        "USD.SOFR.OIS:2Y": 0.0395,
        "EQ.SPOT:AAPL": 225.00,
        "EQ.FWD:AAPL:6M": 229.20,
        "EQ.FWD:AAPL:1Y": 233.50,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["6M", "1Y", "2Y"],
        },
        {"type": "equity_spot", "index": "AAPL"},
        {
            "type": "equity_dividend_curve",
            "index": "AAPL",
            "tenors": ["6M", "1Y"],
        },
    ],
)

div_overrides = {
    "discrete_dividends": [
        {"ex_date": "2027-02-12", "amount": 2.50},
        {"ex_date": "2027-05-14", "amount": 2.50},
        {"ex_date": "2027-08-13", "amount": 2.50},
        {"ex_date": "2027-11-12", "amount": 2.50},
    ]
}


def build_american(
    trade_id: str, strike: float, is_call: bool, use_tree: bool
) -> tq.Trade:
    return tq.Trade.from_payload(
        trade_id,
        {
            "type": "american_stock_option",
            "underlying": "AAPL",
            "expiry_or_tenor": "2027-11-19",
            "strike": strike,
            "call": is_call,
            "contracts": 10.0,
            "multiplier": 100.0,
            "flat_volatility": 0.28,
            "use_tree": use_tree,
            "tree_steps": 200,
            "pde_grid": [220, 160],
            "long": True,
        },
        convention_overrides=div_overrides,
    )


put_tree = build_american("AAPL-260P-TREE", 260.0, False, True)
put_pde = build_american("AAPL-260P-PDE", 260.0, False, False)
call_tree = build_american("AAPL-200C-TREE", 200.0, True, True)
call_pde = build_american("AAPL-200C-PDE", 200.0, True, False)

pv_pt = put_tree.valuation(market).pv
pv_pp = put_pde.valuation(market).pv
pv_ct = call_tree.valuation(market).pv
pv_cp = call_pde.valuation(market).pv

print(f"10x AAPL 260 Amer Put  (Tree) : {pv_pt:,.2f} USD")
print(
    f"10x AAPL 260 Amer Put  (PDE)  : {pv_pp:,.2f} USD "
    f"(Diff {pv_pt - pv_pp:+,.2f} USD)"
)
print(f"10x AAPL 200 Amer Call (Tree) : {pv_ct:,.2f} USD")
print(
    f"10x AAPL 200 Amer Call (PDE)  : {pv_cp:,.2f} USD "
    f"(Diff {pv_ct - pv_cp:+,.2f} USD)"
)
