import tenorquant as tq

cases = [
    ("Neg skew, low nu ", -0.35, 0.20),
    ("Pos skew, low nu ", 0.20, 0.20),
    ("Neg skew, high nu", -0.35, 0.55),
    ("Pos skew, high nu", 0.20, 0.55),
]
hdr = (
    "Regime             | 2.90% Rec | 3.90% ATM | 4.90% Pay"
    " |     Skew |     Bfly"
)
print(hdr)
print("-" * len(hdr))

for label, rho, nu in cases:
    rep = tq.analyze_sabr_smile_report(
        {
            "forward": 0.0390,
            "expiry": 1.0,
            "alpha": 0.0430,
            "beta": 0.50,
            "rho": rho,
            "nu": nu,
            "shift": 0.0200,
            "strikes": [0.0290, 0.0390, 0.0490],
        }
    )
    vols = {}
    for line in rep.to_text().splitlines():
        parts = line.split()
        if parts and parts[0] in ("2.90%", "3.90%", "4.90%"):
            vols[parts[0]] = float(parts[2])
    low, atm, high = vols["2.90%"], vols["3.90%"], vols["4.90%"]
    skew = high - low
    bfly = 0.5 * (low + high) - atm
    print(
        f"{label}  | {low:6.1f} bp | {atm:6.1f} bp | {high:6.1f} bp"
        f" | {skew:+5.1f} bp | {bfly:+5.2f} bp"
    )
