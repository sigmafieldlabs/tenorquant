// Browser and bundler entry point: call `await init()` once before calling the engine.
import init from './tenorquant.js';
import { configureDefaultShow, installFacade } from './shared.js';

configureDefaultShow((html, element) => {
  if (typeof document === 'undefined') {
    throw new Error(
      'a report can only be shown on a page; use toHtml() for its HTML, or setShowHandler() in a worker',
    );
  }
  if (element) {
    const frame = document.createElement('iframe');
    frame.title = 'TenorQuant Report';
    frame.style.cssText = 'width: 100%; height: 860px; border: 0';
    frame.addEventListener('load', () => {
      const page = frame.contentDocument?.documentElement;
      if (page) frame.style.height = `${page.scrollHeight}px`;
    });
    frame.srcdoc = html;
    element.replaceChildren(frame);
    return true;
  }
  const url = URL.createObjectURL(new Blob([html], { type: 'text/html' }));
  if (!window.open(url, '_blank')) {
    URL.revokeObjectURL(url);
    throw new Error('the browser blocked opening a new window; pass a container element to show(element)');
  }
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
  return true;
});

async function initEngine(...args) {
  const out = await init(...args);
  installFacade();
  return out;
}

export default initEngine;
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
