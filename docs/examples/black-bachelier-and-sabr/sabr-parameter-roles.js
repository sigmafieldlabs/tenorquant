import { analyzeSabrSmileReport } from "tenorquant";

const fmtSign = (x, d) => `${x >= 0 ? "+" : ""}${x.toFixed(d)}`;
const cases = [
  ["Neg skew, low nu ", -0.35, 0.2],
  ["Pos skew, low nu ", 0.2, 0.2],
  ["Neg skew, high nu", -0.35, 0.55],
  ["Pos skew, high nu", 0.2, 0.55],
];
const hdr =
  "Regime             | 2.90% Rec | 3.90% ATM | 4.90% Pay" +
  " |     Skew |     Bfly";
console.log(hdr);
console.log("-".repeat(hdr.length));

for (const [label, rho, nu] of cases) {
  const rep = analyzeSabrSmileReport({
    forward: 0.039,
    expiry: 1.0,
    alpha: 0.043,
    beta: 0.5,
    rho,
    nu,
    shift: 0.02,
    strikes: [0.029, 0.039, 0.049],
  });
  const vols = {};
  for (const line of rep.toText().split("\n")) {
    const parts = line.trim().split(/\s+/);
    if (["2.90%", "3.90%", "4.90%"].includes(parts[0])) {
      vols[parts[0]] = Number(parts[2]);
    }
  }
  const [low, atm, high] = [vols["2.90%"], vols["3.90%"], vols["4.90%"]];
  const skew = fmtSign(high - low, 1).padStart(5);
  const bfly = fmtSign(0.5 * (low + high) - atm, 2).padStart(5);
  const c1 = low.toFixed(1).padStart(6);
  const c2 = atm.toFixed(1).padStart(6);
  const c3 = high.toFixed(1).padStart(6);
  console.log(
    `${label}  | ${c1} bp | ${c2} bp | ${c3} bp | ${skew} bp | ${bfly} bp`,
  );
}
