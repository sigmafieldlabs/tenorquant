#!/usr/bin/env python3
"""Cross-check D12 FX pair and fixing metadata against reviewed conventions."""

import argparse
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INPUT = ROOT / "data/reference/initial.json"
VERIFIED_PAIRS = {
    "EUR/USD",
    "USD/JPY",
    "GBP/USD",
    "AUD/USD",
    "NZD/USD",
    "USD/CAD",
    "USD/CHF",
    "EUR/GBP",
    "EUR/JPY",
    "USD/HKD",
    "USD/CNH",
    "USD/CNY",
    "USD/SGD",
    "USD/KRW",
}
WMR_PAIRS = VERIFIED_PAIRS - {"USD/CNH", "USD/CNY", "USD/SGD", "USD/KRW"}


def pair_code(entry):
    return f"{entry['base']}/{entry['quote']}"


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    arguments = parser.parse_args()
    if not arguments.check:
        parser.error("fx_conventions.py is a verification-only script; pass --check")
    document = json.loads(INPUT.read_text(encoding="utf-8"))
    pairs = {pair_code(entry): entry for entry in document["currency_pairs"]}
    assert len(pairs) == 21
    for code, entry in pairs.items():
        expected_status = "verified" if code in VERIFIED_PAIRS else "provisional"
        assert entry["status"] == expected_status, (code, entry["status"])
        assert entry["forward_point_scale"] == 1.0
        assert entry["pip_size"] == (0.01 if code.endswith(("JPY", "KRW")) else 0.0001)
        expected_lag = 1 if code == "USD/CAD" else 2
        assert entry["spot_lag"] == expected_lag, (code, entry["spot_lag"])
        assert entry["provenance"]["source"]
    for code in ("USD/HKD", "USD/CNH"):
        assert pairs[code]["settlement_calendars"] == ["US.SETTLEMENT", "HK.HONGKONG"]
    assert pairs["USD/CNY"]["settlement_calendars"] == ["US.SETTLEMENT", "CN.CHINA"]

    fixings = {entry["id"]: entry for entry in document["fx_fixings"]}
    assert len(fixings) == 16
    for code in WMR_PAIRS:
        identifier = f"WMR.{code.replace('/', '')}.1600.LDN"
        fixing = fixings[identifier]
        assert fixing["fixing_time"] == "16:00 London"
        assert fixing["calendar"] == "GB.LONDON"
        assert fixing["status"] == "verified"
    ecb = fixings["ECB.EURUSD.1410.CET"]
    assert ecb["fixing_time"] == "14:10 CET"
    assert ecb["calendar"] == "EUR.TARGET"
    assert ecb["status"] == "verified"
    tma = fixings["TMA.USDCNH.1100.HKG"]
    assert tma["fixing_time"] == "11:00 Hong Kong"
    assert tma["calendar"] == "HK.HONGKONG"
    assert tma["status"] == "verified"
    saec = fixings["SAEC.USDCNY.0915.BEJ"]
    assert saec["calendar"] == "CN.CHINA" and saec["status"] == "verified"
    kftc = fixings["KFTC.USDKRW.1530.SEL"]
    assert kftc["calendar"] == "KR.KOREA" and kftc["status"] == "verified"
    abs_sgd = fixings["ABS.USDSGD.1130.SGP"]
    assert abs_sgd["calendar"] == "SG.SINGAPORE" and abs_sgd["status"] == "verified"
    ptax = fixings["PTAX.USDBRL.1600.SAO"]
    assert ptax["status"] == "provisional"
    assert ptax["calendar"] == "BR.BRAZIL"
    assert ptax["adjustment"] == "preceding"
    print(
        f"FX conventions verified: {len(VERIFIED_PAIRS)} G10/USDHKD/USDCNH pairs, "
        f"{len(pairs) - len(VERIFIED_PAIRS)} provisional EM pairs, {len(fixings)} fixing indices"
    )


if __name__ == "__main__":
    main()
