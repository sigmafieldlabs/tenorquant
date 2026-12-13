import tenorquant as tq

report = tq.analyze_sabr_smile_report(
    {
        "forward": 0.0390,
        "expiry": 1.0,
        "alpha": 0.0430,
        "beta": 0.50,
        "rho": -0.35,
        "nu": 0.40,
        "shift": 0.0200,
        "discount_factor": 0.9600,
        "notional": 10_000_000.0,
        "strikes": [0.0290, 0.0340, 0.0390, 0.0440, 0.0490],
    }
)
print(report)
report.show()
