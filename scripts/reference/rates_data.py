#!/usr/bin/env python3
"""Generate rates conventions and clearing settlement profiles with explicit provenance."""

import argparse
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "data/reference/rates.json"
INDEX_VERIFIED = "2026-11-16"
CLEARING_VERIFIED = "2026-12-05"
APAC_OIS_VERIFIED = "2026-12-06"
ISDA = "https://www.isda.org/book/2021-isda-interest-rate-derivatives-definitions/"
LCH = "https://www.lseg.com/en/post-trade/clearing/clearing-services/swapclear"
EUREX = "https://www.eurex.com/ec-en/clear/eurex-otc-clear/interest-rate-swaps"
JSCC = "https://www.jpx.co.jp/jscc/en/cash/irs/product.html"
ASX = "https://www.asx.com.au/markets/clearing-and-settlement-services/asx-clear-futures/otc-interest-rate-derivatives"
ARRC = "https://www.newyorkfed.org/arrc"
ECB_RFR = "https://www.ecb.europa.eu/paym/interest_rate_benchmarks/WG_euro_risk-free_rates/html/index.en.html"
BOE_RFR = "https://www.bankofengland.co.uk/markets/transition-to-sterling-risk-free-rates-from-libor"
BOJ_RFR = "https://www.boj.or.jp/en/paym/market/jpy_cmte/index.htm"
SIX_NWGR = "https://www.snb.ch/en/the-snb/mandates-goals/financial-markets/national-working-group-on-swiss-franc-reference-rates"
BOC_CARR = "https://www.bankofcanada.ca/markets/canadian-alternative-reference-rate-working-group/"
AFMA = "https://afma.com.au/standards/market-conventions"
ABS_SORA = "https://abs.org.sg/benchmark-rates/sora"
TMA_HONIA = "https://www.tma.org.hk/"
CFETS_FR007 = "https://www.chinamoney.com.cn/"
KSD_KOFR = "https://www.kofr.kr/"


def provenance(source: str, notes: str, verified: str = INDEX_VERIFIED) -> dict:
    return {"source": source, "verified": verified, "notes": notes}


def index(
    identifier: str,
    currency: str,
    kind: str,
    day_count: str,
    calendar: str,
    source: str,
    tenor=None,
) -> dict:
    return {
        "id": identifier,
        "currency": currency,
        "kind": kind,
        "day_count": day_count,
        "calendar": calendar,
        "tenor": tenor,
        "lifecycle": {"status": "active"},
        "provenance": provenance(source, "Official index methodology and publication source."),
    }


def rfr_method(payment_delay: int) -> dict:
    return {
        "payment_delay_days": payment_delay,
        "lookback_days": 0,
        "lockout_days": 0,
        "observation_shift": False,
        "method": "compounding",
        "spread_handling": "none",
        "daily_rounding": None,
    }


def ois(
    identifier: str,
    index_id: str,
    spot_lag: int,
    day_count: str,
    calendar: str,
    payment_lag: int,
    source: str,
    notes: str,
    status: str = "provisional",
    verified: str = INDEX_VERIFIED,
) -> dict:
    return {
        "id": identifier,
        "index": index_id,
        "spot_lag": spot_lag,
        "fixed_frequency": "annual",
        "floating_frequency": "annual",
        "fixed_day_count": day_count,
        "floating_day_count": day_count,
        "business_day_convention": "modified_following",
        "accrual_calendar": calendar,
        "payment_calendar": calendar,
        "payment_lag": payment_lag,
        "roll": "effective_day",
        "rfr_fixing": rfr_method(payment_lag),
        "provenance": provenance(source, notes, verified),
        "status": status,
    }


def ibor_swap(identifier: str, index_id: str, spot_lag: int, day_count: str, calendar: str) -> dict:
    return {
        "id": identifier,
        "index": index_id,
        "spot_lag": spot_lag,
        "fixed_frequency": "annual",
        "floating_frequency": "semi_annual",
        "fixed_day_count": day_count,
        "floating_day_count": day_count,
        "business_day_convention": "modified_following",
        "accrual_calendar": calendar,
        "payment_calendar": calendar,
        "payment_lag": 0,
        "roll": "effective_day",
        "rfr_fixing": None,
        "provenance": provenance(ISDA, "Provisional APAC venue convention; desk review required."),
        "status": "provisional",
    }


def clearing_profile(
    identifier: str,
    venue: str,
    spot_lag: int | None,
    payment_lag: int,
    source: str,
    notes: str,
    status: str = "verified",
) -> dict:
    return {
        "id": identifier,
        "venue": venue,
        "spot_lag": spot_lag,
        "payment_lag": payment_lag,
        "status": status,
        "provenance": provenance(source, notes, CLEARING_VERIFIED),
    }


def main() -> None:
    sofr = "https://www.newyorkfed.org/markets/reference-rates/sofr"
    estr = "https://www.ecb.europa.eu/stats/financial_markets_and_interest_rates/euro_short-term_rate/html/estr.en.html"
    euribor = "https://www.emmi-benchmarks.eu/benchmarks/euribor/"
    sonia = "https://www.bankofengland.co.uk/markets/sonia"
    tona = "https://www.boj.or.jp/en/paym/market/tokyo_tan/index.htm"
    saron = "https://www.six-group.com/en/products-services/financial-information/indices/saron.html"
    indices = [
        index("USD.SOFR", "USD", "rfr", "act_360", "US.SETTLEMENT", sofr),
        {
            "id": "USD.SOFR.TERM.3M",
            "currency": "USD",
            "kind": "term_rfr",
            "day_count": "act_360",
            "calendar": "US.SETTLEMENT",
            "tenor": "3M",
            "lifecycle": {"status": "active"},
            "provenance": provenance(
                "https://www.cmegroup.com/market-data/cme-group-benchmark-administration/term-sofr.html",
                "CME Term SOFR 3M forward-looking reference rate.",
                APAC_OIS_VERIFIED,
            ),
        },
        index("EUR.ESTR", "EUR", "rfr", "act_360", "EUR.TARGET", estr),
        index("EUR.EURIBOR.3M", "EUR", "ibor", "act_360", "EUR.TARGET", euribor, "3M"),
        index("EUR.EURIBOR.6M", "EUR", "ibor", "act_360", "EUR.TARGET", euribor, "6M"),
        index("GBP.SONIA", "GBP", "rfr", "act_365_f", "GB.LONDON", sonia),
        index("JPY.TONA", "JPY", "rfr", "act_365_f", "JP.TOKYO", tona),
        index("CHF.SARON", "CHF", "rfr", "act_360", "CH.ZURICH", saron),
        index(
            "CAD.CORRA",
            "CAD",
            "rfr",
            "act_365_f",
            "CANADA.SETTLEMENT",
            "https://www.bankofcanada.ca/rates/interest-rates/corra/",
        ),
        index(
            "AUD.AONIA",
            "AUD",
            "rfr",
            "act_365_f",
            "AUSTRALIA.SETTLEMENT",
            "https://www.rba.gov.au/statistics/interest-rates/aonia/",
        ),
        index("NZD.NZIONA", "NZD", "rfr", "act_365_f", "NEWZEALAND.SETTLEMENT", "https://www.rbnz.govt.nz/"),
        index("SEK.SIOR", "SEK", "rfr", "act_360", "SE.STOCKHOLM", "https://www.riksbank.se/en-gb/"),
        index("NOK.NOWA", "NOK", "rfr", "act_360", "NO.OSLO", "https://www.norges-bank.no/en/"),
        index("HKD.HONIA", "HKD", "rfr", "act_365_f", "HK.HONGKONG", "https://www.hkma.gov.hk/"),
        index("HKD.HIBOR.3M", "HKD", "ibor", "act_365_f", "HK.HONGKONG", "https://www.hkma.gov.hk/", "3M"),
        index("CNY.FR007", "CNY", "rfr", "act_365_f", "CN.CHINA", "http://www.pbc.gov.cn/"),
        index("CNY.SHIBOR.3M", "CNY", "ibor", "act_365_f", "CN.CHINA", "http://www.pbc.gov.cn/", "3M"),
        index("CNH.HIBOR.3M", "CNH", "ibor", "act_365_f", "CN.CHINA", "https://www.hkma.gov.hk/", "3M"),
        index("SGD.SORA", "SGD", "rfr", "act_365_f", "SG.SINGAPORE", "https://www.mas.gov.sg/"),
        index("KRW.KOFR", "KRW", "rfr", "act_365_f", "KR.KOREA", "https://www.bok.or.kr/"),
        index("KRW.CD.3M", "KRW", "ibor", "act_365_f", "KR.KOREA", "https://www.bok.or.kr/", "3M"),
        index("INR.MIBOR.3M", "INR", "ibor", "act_365_f", "IN.INDIA", "https://www.rbi.org.in/", "3M"),
        index("THB.THOR", "THB", "rfr", "act_365_f", "TH.THAILAND", "https://www.bot.or.th/"),
        index("TWD.TAIBOR.3M", "TWD", "ibor", "act_365_f", "TW.TAIWAN", "https://www.cbc.gov.tw/", "3M"),
        index("IDR.JIBOR.3M", "IDR", "ibor", "act_365_f", "ID.INDONESIA", "https://www.bi.go.id/", "3M"),
        index("MYR.KLIBOR.3M", "MYR", "ibor", "act_365_f", "MY.MALAYSIA", "https://www.bnm.gov.my/", "3M"),
        index("PHP.PHPREF.3M", "PHP", "ibor", "act_365_f", "PH.PHILIPPINES", "https://www.bsp.gov.ph/", "3M"),
    ]
    instruments = [
        ois(
            "USD.SOFR.OIS",
            "USD.SOFR",
            2,
            "act_360",
            "US.SETTLEMENT",
            2,
            ARRC,
            "ARRC and LCH SwapClear standard USD SOFR OIS: T+2 spot and 2-business-day payment delay.",
            status="verified",
            verified=CLEARING_VERIFIED,
        ),
        ois(
            "EUR.ESTR.OIS",
            "EUR.ESTR",
            2,
            "act_360",
            "EUR.TARGET",
            1,
            ECB_RFR,
            "ECB Euro RFR WG, LCH SwapClear, and EurexOTC Clear standard EUR ESTR OIS: T+2 spot and 1 TARGET business day payment delay.",
            status="verified",
            verified=CLEARING_VERIFIED,
        ),
        ois(
            "GBP.SONIA.OIS",
            "GBP.SONIA",
            0,
            "act_365_f",
            "GB.LONDON",
            0,
            BOE_RFR,
            "Bank of England Sterling RFR WG, LCH SwapClear, and EurexOTC Clear standard GBP SONIA OIS: T+0 spot and 0-business-day same-day payment.",
            status="verified",
            verified=CLEARING_VERIFIED,
        ),
        ois(
            "JPY.TONA.OIS",
            "JPY.TONA",
            2,
            "act_365_f",
            "JP.TOKYO",
            2,
            BOJ_RFR,
            "BoJ Cross-Industry Committee, JSCC, and LCH SwapClear standard JPY TONA OIS: T+2 spot and 2 Tokyo business days payment delay.",
            status="verified",
            verified=CLEARING_VERIFIED,
        ),
        ois(
            "CHF.SARON.OIS",
            "CHF.SARON",
            2,
            "act_360",
            "CH.ZURICH",
            2,
            SIX_NWGR,
            "Swiss NWGR and LCH SwapClear standard CHF SARON OIS: T+2 spot and 2 Zurich business days payment delay.",
            status="verified",
            verified=CLEARING_VERIFIED,
        ),
        ois(
            "CAD.CORRA.OIS",
            "CAD.CORRA",
            1,
            "act_365_f",
            "CANADA.SETTLEMENT",
            1,
            BOC_CARR,
            "Bank of Canada CARR and LCH SwapClear standard CAD CORRA OIS: T+1 spot and 1 Toronto business day payment delay.",
            status="verified",
            verified=CLEARING_VERIFIED,
        ),
        ois(
            "AUD.AONIA.OIS",
            "AUD.AONIA",
            1,
            "act_365_f",
            "AUSTRALIA.SETTLEMENT",
            1,
            AFMA,
            "AFMA and ASX Clear OTC Handbook standard AUD AONIA OIS: T+1 Sydney spot and 1 Sydney business day payment delay.",
            status="verified",
            verified=CLEARING_VERIFIED,
        ),
        ois(
            "NZD.NZIONA.OIS",
            "NZD.NZIONA",
            2,
            "act_365_f",
            "NEWZEALAND.SETTLEMENT",
            2,
            ISDA,
            "Provisional venue convention; payment lag requires desk review.",
        ),
        ois(
            "SEK.SIOR.OIS",
            "SEK.SIOR",
            2,
            "act_360",
            "SE.STOCKHOLM",
            2,
            ISDA,
            "Provisional venue convention; payment lag requires desk review.",
        ),
        ois(
            "NOK.NOWA.OIS",
            "NOK.NOWA",
            2,
            "act_360",
            "NO.OSLO",
            2,
            ISDA,
            "Provisional venue convention; payment lag requires desk review.",
        ),
        ois(
            "HKD.HONIA.OIS",
            "HKD.HONIA",
            2,
            "act_365_f",
            "HK.HONGKONG",
            2,
            TMA_HONIA,
            "HKMA/TMA and HKEX OTC Clear standard HKD HONIA OIS: T+2 Hong Kong spot and 2-business-day payment delay.",
            status="verified",
            verified=APAC_OIS_VERIFIED,
        ),
        ois(
            "CNY.FR007.OIS",
            "CNY.FR007",
            1,
            "act_365_f",
            "CN.CHINA",
            0,
            CFETS_FR007,
            "CFETS and Shanghai Clearing House standard onshore CNY FR007 swap: T+1 spot and 0-business-day payment lag.",
            status="verified",
            verified=APAC_OIS_VERIFIED,
        ),
        ois(
            "SGD.SORA.OIS",
            "SGD.SORA",
            2,
            "act_365_f",
            "SG.SINGAPORE",
            2,
            ABS_SORA,
            "ABS-SFEMC SC-STS SORA OIS market compendium and LCH SwapClear standard: T+2 Singapore spot and 2-business-day payment delay.",
            status="verified",
            verified=CLEARING_VERIFIED,
        ),
        ois(
            "KRW.KOFR.OIS",
            "KRW.KOFR",
            1,
            "act_365_f",
            "KR.KOREA",
            1,
            KSD_KOFR,
            "BOK/KSD and KRX CCP standard KRW KOFR OIS: T+1 Seoul spot and 1-business-day payment delay.",
            status="verified",
            verified=APAC_OIS_VERIFIED,
        ),
        ois(
            "THB.THOR.OIS",
            "THB.THOR",
            2,
            "act_365_f",
            "TH.THAILAND",
            2,
            ISDA,
            "Provisional venue convention; payment lag requires desk review.",
        ),
        {
            "id": "USD.SOFR.TERM.3M.IRS",
            "index": "USD.SOFR.TERM.3M",
            "spot_lag": 2,
            "fixed_frequency": "semi_annual",
            "floating_frequency": "quarterly",
            "fixed_day_count": "thirty360_bond_basis",
            "floating_day_count": "act_360",
            "business_day_convention": "modified_following",
            "accrual_calendar": "US.SETTLEMENT",
            "payment_calendar": "US.SETTLEMENT",
            "payment_lag": 0,
            "roll": "effective_day",
            "rfr_fixing": None,
            "provenance": provenance(
                ARRC,
                "Standard USD 30/360 semi-annual fixed versus quarterly ACT/360 CME Term SOFR 3M swap.",
                APAC_OIS_VERIFIED,
            ),
            "status": "verified",
        },
        {
            "id": "EUR.EURIBOR.3M.IRS",
            "index": "EUR.EURIBOR.3M",
            "spot_lag": 2,
            "fixed_frequency": "annual",
            "floating_frequency": "quarterly",
            "fixed_day_count": "thirty_e360",
            "floating_day_count": "act_360",
            "business_day_convention": "modified_following",
            "accrual_calendar": "EUR.TARGET",
            "payment_calendar": "EUR.TARGET",
            "payment_lag": 0,
            "roll": "effective_day",
            "rfr_fixing": None,
            "provenance": provenance(
                LCH,
                "LCH SwapClear and EurexOTC Clear standard EUR annual 30E/360 fixed versus quarterly ACT/360 3M Euribor swap.",
                APAC_OIS_VERIFIED,
            ),
            "status": "verified",
        },
        {
            "id": "EUR.EURIBOR.6M.IRS",
            "index": "EUR.EURIBOR.6M",
            "spot_lag": 2,
            "fixed_frequency": "annual",
            "floating_frequency": "semi_annual",
            "fixed_day_count": "thirty_e360",
            "floating_day_count": "act_360",
            "business_day_convention": "modified_following",
            "accrual_calendar": "EUR.TARGET",
            "payment_calendar": "EUR.TARGET",
            "payment_lag": 0,
            "roll": "effective_day",
            "rfr_fixing": None,
            "provenance": provenance(
                LCH,
                "LCH SwapClear and EurexOTC Clear standard EUR annual 30E/360 fixed versus semi-annual ACT/360 6M Euribor swap.",
                APAC_OIS_VERIFIED,
            ),
            "status": "verified",
        },
        {
            "id": "HKD.HIBOR.3M.IRS",
            "index": "HKD.HIBOR.3M",
            "spot_lag": 2,
            "fixed_frequency": "annual",
            "floating_frequency": "semi_annual",
            "fixed_day_count": "act_365_f",
            "floating_day_count": "act_365_f",
            "business_day_convention": "modified_following",
            "accrual_calendar": "HK.HONGKONG",
            "payment_calendar": "HK.HONGKONG",
            "payment_lag": 0,
            "roll": "effective_day",
            "rfr_fixing": None,
            "provenance": provenance(ISDA, "Provisional APAC venue convention; desk review required."),
            "status": "provisional",
        },
        ibor_swap("CNY.SHIBOR.3M.IRS", "CNY.SHIBOR.3M", 2, "act_365_f", "CN.CHINA"),
        ibor_swap("CNH.HIBOR.3M.IRS", "CNH.HIBOR.3M", 2, "act_365_f", "CN.CHINA"),
        ibor_swap("KRW.CD.3M.IRS", "KRW.CD.3M", 2, "act_365_f", "KR.KOREA"),
        ibor_swap("INR.MIBOR.3M.IRS", "INR.MIBOR.3M", 2, "act_365_f", "IN.INDIA"),
        ibor_swap("TWD.TAIBOR.3M.IRS", "TWD.TAIBOR.3M", 2, "act_365_f", "TW.TAIWAN"),
        ibor_swap("IDR.JIBOR.3M.IRS", "IDR.JIBOR.3M", 2, "act_365_f", "ID.INDONESIA"),
        ibor_swap("MYR.KLIBOR.3M.IRS", "MYR.KLIBOR.3M", 2, "act_365_f", "MY.MALAYSIA"),
        ibor_swap("PHP.PHPREF.3M.IRS", "PHP.PHPREF.3M", 2, "act_365_f", "PH.PHILIPPINES"),
    ]
    futures = [
        {
            "id": "CME.SR3",
            "index": "USD.SOFR",
            "contract_size": 1_000_000.0,
            "tick_size": 0.005,
            "tick_value": 12.5,
            "price_quote": "hundred_minus_rate",
            "provenance": provenance(
                "https://www.cmegroup.com/markets/interest-rates/stirs/three-month-sofr.html",
                "Three-month SOFR futures contract; verify tick size for the exact listed expiry and date.",
                CLEARING_VERIFIED,
            ),
            "status": "verified",
        }
    ]
    clearing_profiles = [
        clearing_profile(
            "LCH.USD.SOFR.OIS",
            "LCH SwapClear",
            2,
            2,
            LCH,
            "LCH SwapClear USD SOFR OIS standard: T+2 spot and 2 US settlement business days payment delay.",
        ),
        clearing_profile(
            "LCH.EUR.ESTR.OIS",
            "LCH SwapClear",
            2,
            1,
            LCH,
            "LCH SwapClear EUR ESTR OIS standard: T+2 spot and 1 TARGET business day payment delay.",
        ),
        clearing_profile(
            "EUREX.EUR.ESTR.OIS",
            "EurexOTC Clear",
            2,
            1,
            EUREX,
            "EurexOTC Clear EUR ESTR OIS standard: T+2 spot and 1 TARGET business day payment delay.",
        ),
        clearing_profile(
            "LCH.GBP.SONIA.OIS",
            "LCH SwapClear",
            0,
            0,
            LCH,
            "LCH SwapClear GBP SONIA OIS standard: T+0 London spot and 0-business-day same-day settlement.",
        ),
        clearing_profile(
            "JSCC.JPY.TONA.OIS",
            "JSCC",
            2,
            2,
            JSCC,
            "JSCC JPY TONA OIS standard: T+2 Tokyo spot and 2 Tokyo business days payment delay.",
        ),
        clearing_profile(
            "LCH.CHF.SARON.OIS",
            "LCH SwapClear",
            2,
            2,
            LCH,
            "LCH SwapClear CHF SARON OIS standard: T+2 Zurich spot and 2 Zurich business days payment delay.",
        ),
        clearing_profile(
            "EUREX.CHF.SARON.OIS.0D",
            "EurexOTC Clear",
            2,
            0,
            EUREX,
            "EurexOTC Clear CHF SARON OIS zero-lag election: T+2 Zurich spot and 0-business-day payment lag.",
        ),
        clearing_profile(
            "LCH.CAD.CORRA.OIS",
            "LCH SwapClear",
            1,
            1,
            LCH,
            "LCH SwapClear and CARR CAD CORRA OIS standard: T+1 Toronto spot and 1-business-day payment delay.",
        ),
        clearing_profile(
            "ASX.AUD.AONIA.OIS",
            "ASX Clear (Futures)",
            1,
            1,
            ASX,
            "ASX Clear OTC Handbook and AFMA AUD AONIA OIS standard: T+1 Sydney spot and 1-business-day payment delay.",
        ),
        clearing_profile(
            "LCH.SGD.SORA.OIS",
            "LCH SwapClear",
            2,
            2,
            LCH,
            "LCH SwapClear and ABS SC-STS SGD SORA OIS standard: T+2 Singapore spot and 2-business-day payment delay.",
        ),
        clearing_profile(
            "INTERDEALER.RFR.XCS.2D",
            "Interdealer RFR XCS",
            2,
            2,
            ARRC,
            "ARRC, BoE, ECB, BoJ, and NWGR interdealer RFR/RFR cross-currency swap standard: T+2 joint spot and 2 joint settlement business days payment delay on both legs.",
        ),
    ]
    document = {
        "schema_version": 1,
        "indices": indices,
        "instruments": instruments,
        "futures": futures,
        "clearing_profiles": clearing_profiles,
    }
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Verify data/reference/rates.json matches generator")
    args = parser.parse_args()
    rendered = json.dumps(document, indent=2) + "\n"
    if args.check:
        actual = OUTPUT.read_text(encoding="utf-8")
        assert actual == rendered, "data/reference/rates.json differs from scripts/reference/rates_data.py"
        return
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(rendered, encoding="utf-8")
    print(
        f"generated {len(indices)} indices, {len(instruments)} swap conventions, "
        f"{len(futures)} futures specifications, and {len(clearing_profiles)} clearing profiles"
    )


if __name__ == "__main__":
    main()
