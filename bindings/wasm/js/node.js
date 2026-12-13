// Node.js entry point: initializes `tenorquant_bg.wasm` synchronously on import so no `await init()` is required.
import { spawn } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import init, { initSync } from './tenorquant.js';
import { configureDefaultShow, installFacade } from './shared.js';

initSync({ module: readFileSync(new URL('./tenorquant_bg.wasm', import.meta.url)) });
installFacade();

configureDefaultShow((html) => {
  const path = join(tmpdir(), `tenorquant-report-${Date.now()}.html`);
  writeFileSync(path, html);
  if (process.env.TQ_NO_BROWSER) {
    return path;
  }
  const cmd =
    process.platform === 'darwin'
      ? ['open', path]
      : process.platform === 'win32'
        ? ['cmd', '/c', 'start', '', path]
        : ['xdg-open', path];
  const child = spawn(cmd[0], cmd.slice(1), { detached: true, stdio: 'ignore' });
  child.on('error', () => {});
  child.unref();
  return path;
});

export default init;
export * from './tenorquant.js';
export {
  analyzeBaseCorrelationReport,
  analyzeBookVarReport,
  analyzeCreditEventReport,
  analyzeQisAndHedgingReport,
  analyzeRegulatoryCapitalReport,
  analyzeSabrSmileReport,
  analyzeXvaReport,
  comparePricingEnginesReport,
  computeSimm,
  computeWwrCva,
  datasets,
  inspectScheduleReport,
  priceStructuredTemplate,
  runBookScenariosReport,
  setShowHandler,
  validatePayoffDsl,
  validateTradeImport,
} from './shared.js';
