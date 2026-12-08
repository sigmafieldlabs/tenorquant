// Typed Promise Web Worker client for TenorQuant (`ADR-0021` / `AP01`).

export class ValidationError extends Error {
  constructor(message, issues) {
    super(message);
    this.name = 'ValidationError';
    this.issues = issues;
  }
}

export class TenorQuantWorkerClient {
  #worker;
  #isNodeWorker;
  #nextId = 1;
  #pending = new Map();

  constructor(worker, isNodeWorker = false) {
    this.#worker = worker;
    this.#isNodeWorker = isNodeWorker;

    const onMessage = (raw) => {
      const msg = isNodeWorker ? raw : raw?.data;
      const entry = this.#pending.get(msg?.id);
      if (!entry) return;
      this.#pending.delete(msg.id);
      if (msg.ok) {
        entry.resolve(msg.result);
      } else if (Array.isArray(msg.error?.issues)) {
        entry.reject(new ValidationError(msg.error.message, msg.error.issues));
      } else {
        entry.reject(new Error(msg.error?.message ?? 'TenorQuant worker failure'));
      }
    };

    const onError = (err) => {
      for (const entry of this.#pending.values()) {
        entry.reject(err instanceof Error ? err : new Error(String(err)));
      }
      this.#pending.clear();
    };

    if (isNodeWorker) {
      worker.on('message', onMessage);
      worker.on('error', onError);
    } else {
      worker.addEventListener('message', onMessage);
      worker.addEventListener('error', onError);
    }
  }

  static async create(workerUrl) {
    const isNode = typeof process !== 'undefined' && Boolean(process.versions?.node);
    if (isNode) {
      const { Worker: NodeWorker } = await import('node:worker_threads');
      const url = workerUrl ?? new URL('./worker.js', import.meta.url);
      return new TenorQuantWorkerClient(new NodeWorker(url), true);
    }
    const url = workerUrl ?? new URL('./worker.js', import.meta.url);
    return new TenorQuantWorkerClient(new Worker(url, { type: 'module' }), false);
  }

  request(method, params = {}) {
    const id = this.#nextId++;
    return new Promise((resolve, reject) => {
      this.#pending.set(id, { resolve, reject });
      this.#worker.postMessage({ id, method, params });
    });
  }

  version() {
    return this.request('version');
  }

  validatePayoffDsl(script) {
    return this.request('validatePayoffDsl', { script });
  }

  computeSimm(crif) {
    return this.request('computeSimm', { crif });
  }

  computeWwrCva(spec) {
    return this.request('computeWwrCva', { spec });
  }

  calibrateAndValueBook(params) {
    return this.request('calibrateAndValueBook', params);
  }

  calibrateAndRiskBook(params) {
    return this.request('calibrateAndRiskBook', params);
  }

  priceStructuredTemplate(params) {
    return this.request('priceStructuredTemplate', params);
  }

  runSampleG10Explain(params = {}) {
    return this.request('runSampleG10Explain', params);
  }

  getReferenceCatalogue() {
    return this.request('getReferenceCatalogue');
  }

  importInteropTrade(format, payload) {
    return this.request('importInteropTrade', { format, payload });
  }

  inspectMarket(params) {
    return this.request('inspectMarket', params);
  }

  priceTradeDetailed(params) {
    return this.request('priceTradeDetailed', params);
  }

  evaluatePreTrade(params) {
    return this.request('evaluatePreTrade', params);
  }

  explainBook(params) {
    return this.request('explainBook', params);
  }

  analyzeBookRisk(params) {
    return this.request('analyzeBookRisk', params);
  }

  analyzeBookXvaAndCapital(params) {
    return this.request('analyzeBookXvaAndCapital', params);
  }

  async terminate() {
    if (this.#isNodeWorker) {
      await this.#worker.terminate();
    } else {
      this.#worker.terminate();
    }
  }
}
