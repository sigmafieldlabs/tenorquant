#!/usr/bin/env python3
"""Generate versioned initial reference data and optionally check it without rewriting.

Annual refresh procedure:
  .venv/bin/python scripts/reference/reference_data.py \\
      --start-year 2025 --end-year 2032 --version 2027.01.01 --verified 2027-01-01
  .venv/bin/python scripts/reference/reference_data.py --check
"""

import argparse
import datetime
import json
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "data/reference/initial.json"
DEFAULT_VERSION = "2026.11.28"
DEFAULT_VERIFIED = "2026-11-28"
DEFAULT_START_YEAR = 2024
DEFAULT_END_YEAR = 2030
DEFAULT_AUDIT_END_YEAR = 2060

CALENDARS = [
    ("US.SETTLEMENT", ql.UnitedStates(ql.UnitedStates.Settlement), "UnitedStates.Settlement", "https://www.newyorkfed.org/"),
    ("EUR.TARGET", ql.TARGET(), "TARGET", "https://www.ecb.europa.eu/"),
    ("GB.LONDON", ql.UnitedKingdom(), "UnitedKingdom", "https://www.bankofengland.co.uk/"),
    ("JP.TOKYO", ql.Japan(), "Japan", "https://www.boj.or.jp/en/"),
    ("CH.ZURICH", ql.Switzerland(), "Switzerland", "https://www.snb.ch/en/"),
    ("CANADA.SETTLEMENT", ql.Canada(), "Canada", "https://www.bankofcanada.ca/"),
    ("AUSTRALIA.SETTLEMENT", ql.Australia(), "Australia", "https://www.rba.gov.au/"),
    ("NEWZEALAND.SETTLEMENT", ql.NewZealand(), "NewZealand", "https://www.rbnz.govt.nz/"),
    ("SE.STOCKHOLM", ql.Sweden(), "Sweden", "https://www.riksbank.se/en-gb/"),
    ("NO.OSLO", ql.Norway(), "Norway", "https://www.norges-bank.no/en/"),
    ("HK.HONGKONG", ql.HongKong(), "HongKong", "https://www.hkma.gov.hk/"),
    ("CN.CHINA", ql.China(), "China", "http://www.pbc.gov.cn/"),
    ("SG.SINGAPORE", ql.Singapore(), "Singapore", "https://www.mas.gov.sg/"),
    ("KR.KOREA", ql.SouthKorea(), "SouthKorea", "https://www.bok.or.kr/"),
    ("IN.INDIA", ql.India(), "India", "https://www.rbi.org.in/"),
    ("TH.THAILAND", ql.Thailand(), "Thailand", "https://www.bot.or.th/"),
    ("TW.TAIWAN", ql.Taiwan(), "Taiwan", "https://www.cbc.gov.tw/"),
    ("ID.INDONESIA", ql.Indonesia(), "Indonesia", "https://www.bi.go.id/"),
    ("MY.MALAYSIA", ql.Malaysia(), "Malaysia", "https://www.bnm.gov.my/"),
    ("PH.PHILIPPINES", ql.Philippines(), "Philippines", "https://www.bsp.gov.ph/"),
    ("BR.BRAZIL", ql.Brazil(), "Brazil", "https://www.bcb.gov.br/"),
    ("US.NYSE", ql.UnitedStates(ql.UnitedStates.NYSE), "UnitedStates.NYSE", "https://www.nyse.com/markets/hours-calendars"),
    ("HK.HKEX", ql.HongKong(ql.HongKong.HKEx), "HongKong.HKEx", "https://www.hkex.com.hk/Services/Trading-hours-and-Severe-Weather-Arrangements/Trading-Calendar?sc_lang=en"),
    ("US.NERC", ql.UnitedStates(ql.UnitedStates.NERC), "UnitedStates.NERC", "https://www.nerc.com/"),
    ("UK.LME", ql.UnitedKingdom(ql.UnitedKingdom.Metals), "UnitedKingdom.Metals", "https://www.lme.com/en/Trading/Trading-venues/Trading-times-and-calendars"),
]

# Officially stable statutory recurrence rules (D3 / ADR-0024).
# Calendars driven by lunar dates, royal/civic decrees, or bridge-day proclamations retain
# empty `rules` and explicit generated `additions` inside the declared coverage window.
STATUTORY_RULES: dict[str, list[dict]] = {
    "US.SETTLEMENT": [
        {"kind": "fixed", "month": 1, "day": 1, "substitution": "friday_monday"},
        {"kind": "nth_weekday", "month": 1, "weekday": "monday", "nth": "third"},
        {"kind": "nth_weekday", "month": 2, "weekday": "monday", "nth": "third"},
        {"kind": "last_weekday", "month": 5, "weekday": "monday"},
        {"kind": "fixed", "month": 6, "day": 19, "substitution": "friday_monday"},
        {"kind": "fixed", "month": 7, "day": 4, "substitution": "friday_monday"},
        {"kind": "nth_weekday", "month": 9, "weekday": "monday", "nth": "first"},
        {"kind": "nth_weekday", "month": 10, "weekday": "monday", "nth": "second"},
        {"kind": "fixed", "month": 11, "day": 11, "substitution": "friday_monday"},
        {"kind": "nth_weekday", "month": 11, "weekday": "thursday", "nth": "fourth"},
        {"kind": "fixed", "month": 12, "day": 25, "substitution": "friday_monday"},
    ],
    "US.NYSE": [
        {"kind": "fixed", "month": 1, "day": 1, "substitution": "sunday_to_monday"},
        {"kind": "nth_weekday", "month": 1, "weekday": "monday", "nth": "third"},
        {"kind": "nth_weekday", "month": 2, "weekday": "monday", "nth": "third"},
        {"kind": "easter_relative", "offset_days": -2},
        {"kind": "last_weekday", "month": 5, "weekday": "monday"},
        {"kind": "fixed", "month": 6, "day": 19, "substitution": "friday_monday"},
        {"kind": "fixed", "month": 7, "day": 4, "substitution": "friday_monday"},
        {"kind": "nth_weekday", "month": 9, "weekday": "monday", "nth": "first"},
        {"kind": "nth_weekday", "month": 11, "weekday": "thursday", "nth": "fourth"},
        {"kind": "fixed", "month": 12, "day": 25, "substitution": "friday_monday"},
    ],
    "EUR.TARGET": [
        {"kind": "fixed", "month": 1, "day": 1, "substitution": "none"},
        {"kind": "easter_relative", "offset_days": -2},
        {"kind": "easter_relative", "offset_days": 1},
        {"kind": "fixed", "month": 5, "day": 1, "substitution": "none"},
        {"kind": "fixed", "month": 12, "day": 25, "substitution": "none"},
        {"kind": "fixed", "month": 12, "day": 26, "substitution": "none"},
    ],
    "GB.LONDON": [
        {"kind": "fixed", "month": 1, "day": 1, "substitution": "following_monday"},
        {"kind": "easter_relative", "offset_days": -2},
        {"kind": "easter_relative", "offset_days": 1},
        {"kind": "nth_weekday", "month": 5, "weekday": "monday", "nth": "first"},
        {"kind": "last_weekday", "month": 5, "weekday": "monday"},
        {"kind": "last_weekday", "month": 8, "weekday": "monday"},
        {"kind": "consecutive_fixed", "month": 12, "first_day": 25, "second_day": 26},
    ],
    "CH.ZURICH": [
        {"kind": "fixed", "month": 1, "day": 1, "substitution": "none"},
        {"kind": "fixed", "month": 1, "day": 2, "substitution": "none"},
        {"kind": "easter_relative", "offset_days": -2},
        {"kind": "easter_relative", "offset_days": 1},
        {"kind": "fixed", "month": 5, "day": 1, "substitution": "none"},
        {"kind": "easter_relative", "offset_days": 39},
        {"kind": "easter_relative", "offset_days": 50},
        {"kind": "fixed", "month": 8, "day": 1, "substitution": "none"},
        {"kind": "fixed", "month": 12, "day": 25, "substitution": "none"},
        {"kind": "fixed", "month": 12, "day": 26, "substitution": "none"},
    ],
    "SE.STOCKHOLM": [
        {"kind": "fixed", "month": 1, "day": 1, "substitution": "none"},
        {"kind": "fixed", "month": 1, "day": 6, "substitution": "none"},
        {"kind": "easter_relative", "offset_days": -2},
        {"kind": "easter_relative", "offset_days": 1},
        {"kind": "fixed", "month": 5, "day": 1, "substitution": "none"},
        {"kind": "easter_relative", "offset_days": 39},
        {"kind": "fixed", "month": 6, "day": 6, "substitution": "none"},
        {"kind": "weekday_in_range", "month": 6, "start_day": 19, "end_day": 25, "weekday": "friday"},
        {"kind": "fixed", "month": 12, "day": 24, "substitution": "none"},
        {"kind": "fixed", "month": 12, "day": 25, "substitution": "none"},
        {"kind": "fixed", "month": 12, "day": 26, "substitution": "none"},
        {"kind": "fixed", "month": 12, "day": 31, "substitution": "none"},
    ],
    "NO.OSLO": [
        {"kind": "fixed", "month": 1, "day": 1, "substitution": "none"},
        {"kind": "easter_relative", "offset_days": -3},
        {"kind": "easter_relative", "offset_days": -2},
        {"kind": "easter_relative", "offset_days": 1},
        {"kind": "fixed", "month": 5, "day": 1, "substitution": "none"},
        {"kind": "fixed", "month": 5, "day": 17, "substitution": "none"},
        {"kind": "easter_relative", "offset_days": 39},
        {"kind": "easter_relative", "offset_days": 50},
        {"kind": "fixed", "month": 12, "day": 24, "substitution": "none"},
        {"kind": "fixed", "month": 12, "day": 25, "substitution": "none"},
        {"kind": "fixed", "month": 12, "day": 26, "substitution": "none"},
    ],
    "US.NERC": [
        {"kind": "fixed", "month": 1, "day": 1, "substitution": "sunday_to_monday"},
        {"kind": "last_weekday", "month": 5, "weekday": "monday"},
        {"kind": "fixed", "month": 7, "day": 4, "substitution": "sunday_to_monday"},
        {"kind": "nth_weekday", "month": 9, "weekday": "monday", "nth": "first"},
        {"kind": "nth_weekday", "month": 11, "weekday": "thursday", "nth": "fourth"},
        {"kind": "fixed", "month": 12, "day": 25, "substitution": "sunday_to_monday"},
    ],
    "UK.LME": [
        {"kind": "fixed", "month": 1, "day": 1, "substitution": "following_monday"},
        {"kind": "easter_relative", "offset_days": -2},
        {"kind": "easter_relative", "offset_days": 1},
        {"kind": "nth_weekday", "month": 5, "weekday": "monday", "nth": "first"},
        {"kind": "last_weekday", "month": 5, "weekday": "monday"},
        {"kind": "last_weekday", "month": 8, "weekday": "monday"},
        {"kind": "consecutive_fixed", "month": 12, "first_day": 25, "second_day": 26},
    ],
}

CURRENCIES = [
    ("USD", 2, "US.SETTLEMENT", "act_360", 2),
    ("EUR", 2, "EUR.TARGET", "act_360", 2),
    ("GBP", 2, "GB.LONDON", "act_365_f", 0),
    ("JPY", 0, "JP.TOKYO", "act_365_f", 2),
    ("CHF", 2, "CH.ZURICH", "act_360", 2),
    ("CAD", 2, "CANADA.SETTLEMENT", "act_365_f", 2),
    ("AUD", 2, "AUSTRALIA.SETTLEMENT", "act_365_f", 2),
    ("NZD", 2, "NEWZEALAND.SETTLEMENT", "act_365_f", 2),
    ("SEK", 2, "SE.STOCKHOLM", "act_360", 2),
    ("NOK", 2, "NO.OSLO", "act_360", 2),
    ("HKD", 2, "HK.HONGKONG", "act_365_f", 2),
    ("CNY", 2, "CN.CHINA", "act_365_f", 2),
    ("CNH", 2, "CN.CHINA", "act_365_f", 2),
    ("SGD", 2, "SG.SINGAPORE", "act_365_f", 2),
    ("KRW", 0, "KR.KOREA", "act_365_f", 2),
    ("INR", 2, "IN.INDIA", "act_365_f", 2),
    ("THB", 2, "TH.THAILAND", "act_365_f", 2),
    ("TWD", 2, "TW.TAIWAN", "act_365_f", 2),
    ("IDR", 2, "ID.INDONESIA", "act_365_f", 2),
    ("MYR", 2, "MY.MALAYSIA", "act_365_f", 2),
    ("PHP", 2, "PH.PHILIPPINES", "act_365_f", 2),
    ("BRL", 2, "BR.BRAZIL", "bus252", 0),
]

WEEKDAY_INDEX = {
    "monday": 0,
    "tuesday": 1,
    "wednesday": 2,
    "thursday": 3,
    "friday": 4,
    "saturday": 5,
    "sunday": 6,
}

NTH_ORDINAL = {
    "first": 1,
    "second": 2,
    "third": 3,
    "fourth": 4,
}


def iso(value: ql.Date) -> str:
    return f"{value.year():04d}-{value.month():02d}-{value.dayOfMonth():02d}"


def easter_sunday(year: int) -> datetime.date:
    a = year % 19
    b = year // 100
    c = year % 100
    d = b // 4
    e = b % 4
    f = (b + 8) // 25
    g = (b - f + 1) // 3
    h = (19 * a + b - d - g + 15) % 30
    i = c // 4
    k = c % 4
    l = (32 + 2 * e + 2 * i - h - k) % 7
    m = (a + 11 * h + 22 * l) // 451
    month = (h + l - 7 * m + 114) // 31
    day = ((h + l - 7 * m + 114) % 31) + 1
    return datetime.date(year, month, day)


def eval_rule(rule: dict, year: int) -> list[datetime.date]:
    kind = rule["kind"]
    if kind == "fixed":
        d = datetime.date(year, rule["month"], rule["day"])
        sub = rule["substitution"]
        if sub == "none":
            return [d]
        if sub == "following_monday":
            if d.weekday() == 5:
                return [d + datetime.timedelta(days=2)]
            if d.weekday() == 6:
                return [d + datetime.timedelta(days=1)]
            return [d]
        if sub == "friday_monday":
            if d.weekday() == 5:
                return [d - datetime.timedelta(days=1)]
            if d.weekday() == 6:
                return [d + datetime.timedelta(days=1)]
            return [d]
        if sub == "sunday_to_monday":
            if d.weekday() == 6:
                return [d + datetime.timedelta(days=1)]
            return [d]
        raise ValueError(f"unsupported weekend substitution {sub}")
    if kind == "consecutive_fixed":
        first = datetime.date(year, rule["month"], rule["first_day"])
        second = datetime.date(year, rule["month"], rule["second_day"])
        if first.weekday() == 4:
            return [first, first + datetime.timedelta(days=3)]
        if first.weekday() == 5:
            return [first + datetime.timedelta(days=2), first + datetime.timedelta(days=3)]
        if first.weekday() == 6:
            return [second, second + datetime.timedelta(days=1)]
        return [first, second]
    if kind == "nth_weekday":
        wd = WEEKDAY_INDEX[rule["weekday"]]
        nth = rule["nth"]
        if nth == "last":
            return eval_rule({"kind": "last_weekday", "month": rule["month"], "weekday": rule["weekday"]}, year)
        d = datetime.date(year, rule["month"], 1)
        while d.weekday() != wd:
            d += datetime.timedelta(days=1)
        return [d + datetime.timedelta(days=7 * (NTH_ORDINAL[nth] - 1))]
    if kind == "last_weekday":
        wd = WEEKDAY_INDEX[rule["weekday"]]
        month = rule["month"]
        d = (
            datetime.date(year, month + 1, 1) - datetime.timedelta(days=1)
            if month < 12
            else datetime.date(year, 12, 31)
        )
        while d.weekday() != wd:
            d -= datetime.timedelta(days=1)
        return [d]
    if kind == "weekday_in_range":
        wd = WEEKDAY_INDEX[rule["weekday"]]
        for day in range(rule["start_day"], rule["end_day"] + 1):
            candidate = datetime.date(year, rule["month"], day)
            if candidate.weekday() == wd:
                return [candidate]
        raise ValueError(f"no {rule['weekday']} in range for {year}")
    if kind == "easter_relative":
        return [easter_sunday(year) + datetime.timedelta(days=rule["offset_days"])]
    raise ValueError(f"unsupported holiday rule {kind}")


def rule_weekday_holidays(rules: list[dict], start_year: int, end_year: int) -> set[str]:
    dates: set[datetime.date] = set()
    for y in range(start_year - 1, end_year + 2):
        for rule in rules:
            for d in eval_rule(rule, y):
                if start_year <= d.year <= end_year and d.weekday() < 5:
                    dates.add(d)
    return {d.isoformat() for d in dates}


def provenance(source: str, verified: str, notes: str) -> dict:
    return {"source": source, "verified": verified, "notes": notes}


def pair(
    base: str,
    quote: str,
    calendars: list[str],
    verified: str,
    pip: float = 0.0001,
    spot_lag: int = 2,
    status: str = "provisional",
) -> dict:
    return {
        "base": base,
        "quote": quote,
        "spot_lag": spot_lag,
        "settlement_calendars": calendars,
        "usd_holiday_rule": "include",
        "pip_size": pip,
        "forward_point_scale": 1.0,
        "provenance": provenance(
            "https://www.cmegroup.com/content/dam/cmegroup/documents/ebs_value-date-calendar.pdf",
            verified,
            (
                "Independently cross-checked settlement and quotation conventions."
                if status == "verified"
                else "Provisional settlement convention; venue review required."
            ),
        ),
        "status": status,
    }


def fx_fixing(
    identifier: str,
    base: str,
    quote: str,
    time: str,
    calendar: str,
    verified: str,
    adjustment: str = "unadjusted",
    source: str = "https://www.lseg.com/en/data-analytics/financial-data/fx-rates",
    status: str = "provisional",
) -> dict:
    return {
        "id": identifier,
        "pair": {"base": base, "quote": quote},
        "fixing_time": time,
        "calendar": calendar,
        "adjustment": adjustment,
        "provenance": provenance(
            source,
            verified,
            (
                "Independently verified FX fixing index and calendar."
                if status == "verified"
                else "Provisional FX fixing convention; administrator review required."
            ),
        ),
        "status": status,
    }


def build(
    start_year: int = DEFAULT_START_YEAR,
    end_year: int = DEFAULT_END_YEAR,
    version: str = DEFAULT_VERSION,
    verified: str = DEFAULT_VERIFIED,
    audit_end_year: int = DEFAULT_AUDIT_END_YEAR,
) -> dict:
    start = ql.Date(1, 1, start_year)
    end = ql.Date(31, 12, end_year)
    calendars = []
    for identifier, calendar, implementation, official in CALENDARS:
        ql_holidays = {iso(value) for value in calendar.holidayList(start, end, False)}
        rules = STATUTORY_RULES.get(identifier, [])
        if rules:
            rule_hols = rule_weekday_holidays(rules, start_year, end_year)
            additions = sorted(ql_holidays - rule_hols)
            removals = sorted(rule_hols - ql_holidays)
            if audit_end_year >= start_year:
                audit_ql = {
                    iso(value)
                    for value in calendar.holidayList(
                        ql.Date(1, 1, start_year), ql.Date(31, 12, audit_end_year), False
                    )
                }
                audit_rules = (
                    rule_weekday_holidays(rules, start_year, audit_end_year)
                    | set(additions)
                ) - set(removals)
                if audit_ql != audit_rules:
                    diff = sorted(audit_ql ^ audit_rules)[:5]
                    raise RuntimeError(
                        f"{identifier} statutory rules diverge from QuantLib before {audit_end_year}: {diff}"
                    )
            note = (
                f"Statutory recurrence rules cross-checked against QuantLib-Python {ql.__version__} "
                f"({implementation}) across {start_year}-{audit_end_year}; "
                f"{start_year}-{end_year} ad hoc exception window reviewed. Official source: {official}"
            )
        else:
            additions = sorted(ql_holidays)
            removals = []
            note = (
                f"Generated with QuantLib-Python {ql.__version__} using {implementation}; "
                f"{start_year}-{end_year} holiday list. Production review source: {official}"
            )
        calendars.append(
            {
                "calendar": {
                    "id": identifier,
                    "weekend": ["saturday", "sunday"],
                    "rules": rules,
                    **({"rules_from_year": start_year} if rules else {}),
                    "additions": additions,
                    "removals": removals,
                    "joint": None,
                    "coverage": {"start": iso(start), "end": iso(end)},
                },
                "provenance": provenance("https://github.com/lballabio/QuantLib", verified, note),
            }
        )
    currencies = []
    money_market = []
    for code, minor_units, calendar, day_count, spot_lag in CURRENCIES:
        currencies.append(
            {
                "currency": code,
                "minor_units": minor_units,
                "provenance": provenance(
                    "https://www.six-group.com/en/products-services/financial-information/data-standards.html",
                    verified,
                    "ISO 4217 code and minor units.",
                ),
            }
        )
        money_market.append(
            {
                "currency": code,
                "day_count": day_count,
                "spot_lag": spot_lag,
                "calendar": calendar,
                "provenance": provenance(
                    "https://www.opengamma.com/sites/default/files/interest-rate-instruments-and-market-conventions-guide.pdf",
                    verified,
                    "Plain-deposit convention; production desk review required.",
                ),
            }
        )
    return {
        "schema_version": 1,
        "version": version,
        "currencies": currencies,
        "calendars": calendars,
        "money_market": money_market,
        "currency_pairs": [
            pair("EUR", "USD", ["EUR.TARGET", "US.SETTLEMENT"], verified, status="verified"),
            pair("USD", "JPY", ["US.SETTLEMENT", "JP.TOKYO"], verified, 0.01, status="verified"),
            pair("GBP", "USD", ["GB.LONDON", "US.SETTLEMENT"], verified, status="verified"),
            pair("AUD", "USD", ["AUSTRALIA.SETTLEMENT", "US.SETTLEMENT"], verified, status="verified"),
            pair("NZD", "USD", ["NEWZEALAND.SETTLEMENT", "US.SETTLEMENT"], verified, status="verified"),
            pair("USD", "CAD", ["US.SETTLEMENT", "CANADA.SETTLEMENT"], verified, spot_lag=1, status="verified"),
            pair("USD", "CHF", ["US.SETTLEMENT", "CH.ZURICH"], verified, status="verified"),
            pair("EUR", "GBP", ["EUR.TARGET", "GB.LONDON"], verified, status="verified"),
            pair("EUR", "JPY", ["EUR.TARGET", "JP.TOKYO"], verified, 0.01, status="verified"),
            pair("USD", "HKD", ["US.SETTLEMENT", "HK.HONGKONG"], verified, status="verified"),
            pair("USD", "CNH", ["US.SETTLEMENT", "HK.HONGKONG"], verified, status="verified"),
            pair("USD", "CNY", ["US.SETTLEMENT", "CN.CHINA"], verified, status="verified"),
            pair("USD", "SGD", ["US.SETTLEMENT", "SG.SINGAPORE"], verified, status="verified"),
            pair("USD", "KRW", ["US.SETTLEMENT", "KR.KOREA"], verified, 0.01, status="verified"),
            pair("USD", "INR", ["US.SETTLEMENT", "IN.INDIA"], verified),
            pair("USD", "THB", ["US.SETTLEMENT", "TH.THAILAND"], verified),
            pair("USD", "TWD", ["US.SETTLEMENT", "TW.TAIWAN"], verified),
            pair("USD", "IDR", ["US.SETTLEMENT", "ID.INDONESIA"], verified),
            pair("USD", "MYR", ["US.SETTLEMENT", "MY.MALAYSIA"], verified),
            pair("USD", "PHP", ["US.SETTLEMENT", "PH.PHILIPPINES"], verified),
            pair("USD", "BRL", ["US.SETTLEMENT", "BR.BRAZIL"], verified),
        ],
        "fx_fixings": [
            fx_fixing("WMR.EURUSD.1600.LDN", "EUR", "USD", "16:00 London", "GB.LONDON", verified, status="verified"),
            fx_fixing("WMR.USDJPY.1600.LDN", "USD", "JPY", "16:00 London", "GB.LONDON", verified, status="verified"),
            fx_fixing("WMR.GBPUSD.1600.LDN", "GBP", "USD", "16:00 London", "GB.LONDON", verified, status="verified"),
            fx_fixing("WMR.AUDUSD.1600.LDN", "AUD", "USD", "16:00 London", "GB.LONDON", verified, status="verified"),
            fx_fixing("WMR.NZDUSD.1600.LDN", "NZD", "USD", "16:00 London", "GB.LONDON", verified, status="verified"),
            fx_fixing("WMR.USDCAD.1600.LDN", "USD", "CAD", "16:00 London", "GB.LONDON", verified, status="verified"),
            fx_fixing("WMR.USDCHF.1600.LDN", "USD", "CHF", "16:00 London", "GB.LONDON", verified, status="verified"),
            fx_fixing("WMR.EURGBP.1600.LDN", "EUR", "GBP", "16:00 London", "GB.LONDON", verified, status="verified"),
            fx_fixing("WMR.EURJPY.1600.LDN", "EUR", "JPY", "16:00 London", "GB.LONDON", verified, status="verified"),
            fx_fixing("WMR.USDHKD.1600.LDN", "USD", "HKD", "16:00 London", "GB.LONDON", verified, status="verified"),
            fx_fixing(
                "ECB.EURUSD.1410.CET",
                "EUR",
                "USD",
                "14:10 CET",
                "EUR.TARGET",
                verified,
                source="https://www.ecb.europa.eu/stats/policy_and_exchange_rates/euro_reference_exchange_rates/html/index.en.html",
                status="verified",
            ),
            fx_fixing(
                "TMA.USDCNH.1100.HKG",
                "USD",
                "CNH",
                "11:00 Hong Kong",
                "HK.HONGKONG",
                verified,
                source="https://www.tma.org.hk/information/news-press-releases/press-release-launch-of-spot-usdcny-hk-fixing-186",
                status="verified",
            ),
            fx_fixing(
                "SAEC.USDCNY.0915.BEJ",
                "USD",
                "CNY",
                "09:15 Beijing",
                "CN.CHINA",
                verified,
                "preceding",
                "https://www.chinamoney.com.cn/english/bmkcpr/",
                status="verified",
            ),
            fx_fixing(
                "KFTC.USDKRW.1530.SEL",
                "USD",
                "KRW",
                "15:30 Seoul",
                "KR.KOREA",
                verified,
                "preceding",
                "http://www.smbs.biz/Eng/ExRate/TodayExRate.jsp",
                status="verified",
            ),
            fx_fixing(
                "ABS.USDSGD.1130.SGP",
                "USD",
                "SGD",
                "11:30 Singapore",
                "SG.SINGAPORE",
                verified,
                "unadjusted",
                "https://abs.org.sg/rates-sibor",
                status="verified",
            ),
            fx_fixing(
                "PTAX.USDBRL.1600.SAO",
                "USD",
                "BRL",
                "16:00 Sao Paulo",
                "BR.BRAZIL",
                verified,
                "preceding",
                "https://www.bcb.gov.br/en/currencyconversion",
            ),
        ],
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--start-year", type=int, default=DEFAULT_START_YEAR)
    parser.add_argument("--end-year", type=int, default=DEFAULT_END_YEAR)
    parser.add_argument("--audit-end-year", type=int, default=DEFAULT_AUDIT_END_YEAR)
    parser.add_argument("--version", default=DEFAULT_VERSION)
    parser.add_argument("--verified", default=DEFAULT_VERIFIED)
    arguments = parser.parse_args()
    document = build(
        start_year=arguments.start_year,
        end_year=arguments.end_year,
        version=arguments.version,
        verified=arguments.verified,
        audit_end_year=arguments.audit_end_year,
    )
    if arguments.check:
        existing = json.loads(OUTPUT.read_text(encoding="utf-8"))
        if existing != document:
            raise SystemExit(f"reference data differs from generator: {OUTPUT}")
        rule_backed = sum(1 for entry in document["calendars"] if entry["calendar"]["rules"])
        print(
            f"reference data matches QuantLib {ql.__version__}: "
            f"{len(document['calendars'])} calendars ({rule_backed} statutory rule-backed through {arguments.audit_end_year})"
        )
        return
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8")
    print(f"generated {len(document['calendars'])} calendars with QuantLib {ql.__version__} at {OUTPUT}")


if __name__ == "__main__":
    main()
