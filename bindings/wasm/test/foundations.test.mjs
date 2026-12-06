import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';

import init, {
  compute_simm_public_json,
  covered_interest_forward,
  date_add_days,
  discount_factor,
  expand_structured_payoff_json,
  validate_payoff_dsl,
  validate_trade_import_json,
  version,
} from '../pkg/tenorquant.js';

const module = await readFile(new URL('../pkg/tenorquant_bg.wasm', import.meta.url));
await init({ module_or_path: module });

test('the package exposes its version and numerical functions', () => {
  assert.equal(version(), '0.1.0');
  assert.equal(date_add_days('2026-02-28', 1), '2026-03-01');
  assert.ok(Math.abs(discount_factor(0.04, 2.0) - Math.exp(-0.08)) < 1e-14);
  assert.ok(Math.abs(covered_interest_forward(1.2, 0.98, 0.95) - 1.2 * 0.98 / 0.95) < 1e-14);
});

test('invalid external input returns a JavaScript error', () => {
  assert.throws(() => date_add_days('2026-02-30', 1), /invalid date/i);
});

test('payoff DSL and structured templates validate in WASM without binding-layer math', async () => {
  const dsl = `payoff "JS_NOTE" currency USD collateral USD {
    event 2027-05-20 {
      let s = observe("FX.EURUSD", 2027-05-20);
      if s > 1.08 {
        pay 5000.0 USD on 2027-05-24;
      }
    }
  }`;
  const json = validate_payoff_dsl(dsl);
  assert.match(json, /"JS_NOTE"/);
  assert.throws(() => validate_payoff_dsl(dsl.replace('FX.EURUSD', 'UNKNOWN.OBS')));

  const tplJson = await readFile(new URL('../../../data/demo/structured-template.json', import.meta.url), 'utf8');
  const expanded = expand_structured_payoff_json(tplJson);
  assert.ok(typeof expanded === 'string' && expanded.includes('DEMO_FX_TARF'));
});

test('CRIF SIMM margin and CDM/FpML/TradeEnvelope interop validate in WASM', async () => {
  const crifJson = await readFile(new URL('../../../data/demo/crif.json', import.meta.url), 'utf8');
  const im = compute_simm_public_json(crifJson);
  assert.ok(Number.isFinite(im) && im > 0.0);

  const envJson = await readFile(new URL('../../../data/demo/trade-envelope.json', import.meta.url), 'utf8');
  const roundtrip = validate_trade_import_json('envelope', envJson);
  assert.match(roundtrip, /"USD\.SOFR\.OIS"/);

  const fpml = '<FpML><trade><tradeId>WASM-SWAP-1</tradeId><swap><convention>USD.SOFR.OIS</convention><tenor>5Y</tenor><notional>1000000</notional><fixedRate>0.04</fixedRate></swap></trade></FpML>';
  const fromFpml = validate_trade_import_json('fpml', fpml);
  assert.match(fromFpml, /"WASM-SWAP-1"/);
  assert.throws(() => validate_trade_import_json('unknown', fpml));
});
