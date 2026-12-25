// Web workers (milestone 8): Monaco's `editor.createWebWorker` and the
// bundled language workers, over the pinned worker code in
// web/pinned/vs/ (vendored unchanged by scripts/vendor-pinned.cjs).
//
// The main-thread side mirrors Monaco's WebWorkerClient protocol
// (base/common/worker/webWorker.js), EditorWorkerClient model syncing
// (editor/browser/services/editorWorkerService.js +
// textModelSync.impl.js) and MonacoWebWorkerImpl
// (editor/standalone/browser/standaloneWebWorker.js): the worker code
// itself is Monaco's, byte for byte; only this RPC/model-sync glue is
// Rustaco's, as with the rest of the shell.

import { modelService } from './model.js';

let workerIdPool = 0;

const PINNED = {
  editor: './pinned/vs/editor/editor.worker.js',
  css: './pinned/vs/languages/features/css/css.worker.js',
  html: './pinned/vs/languages/features/html/html.worker.js',
  json: './pinned/vs/languages/features/json/json.worker.js',
  typescript: './pinned/vs/languages/features/typescript/ts.worker.js',
};

/** The pinned worker module URL for a bundled label, if any. */
export function pinnedWorkerUrl(label) {
  const rel = PINNED[label];
  return rel ? new URL(rel, import.meta.url).href : null;
}

/**
 * Create the raw Worker for a label, honouring
 * `MonacoEnvironment.getWorker` / `getWorkerUrl` as Monaco does, and
 * falling back to the pinned bundled worker.
 */
function createRawWorker(label) {
  const env = globalThis.MonacoEnvironment;
  if (env && typeof env.getWorker === 'function') {
    return Promise.resolve(env.getWorker('workerMain.js', label));
  }
  let url = null;
  if (env && typeof env.getWorkerUrl === 'function') {
    url = env.getWorkerUrl('workerMain.js', label);
  }
  url ??= pinnedWorkerUrl(label) ?? pinnedWorkerUrl('editor');
  // Monaco loads workers through a blob bootstrap that imports the
  // module and posts 'vscode-worker-ready'.
  const blob = new Blob([
    `globalThis._VSCODE_NLS_MESSAGES = undefined;`,
    `globalThis._VSCODE_NLS_LANGUAGE = undefined;`,
    `const ttPolicy = globalThis.trustedTypes?.createPolicy('defaultWorkerFactory', { createScriptURL: value => value });`,
    `globalThis.workerttPolicy = ttPolicy;`,
    `await import(ttPolicy?.createScriptURL(${JSON.stringify(url)}) ?? ${JSON.stringify(url)});`,
    `globalThis.postMessage({ type: 'vscode-worker-ready' });`,
  ], { type: 'application/javascript' });
  const blobUrl = URL.createObjectURL(blob);
  const worker = new Worker(blobUrl, { name: label, type: 'module' });
  return new Promise((resolve, reject) => {
    worker.onmessage = (e) => {
      if (e.data && e.data.type === 'vscode-worker-ready') {
        worker.onmessage = null;
        URL.revokeObjectURL(blobUrl);
        resolve(worker);
      }
    };
    worker.onerror = (e) => {
      URL.revokeObjectURL(blobUrl);
      reject(e);
    };
  });
}

const isEventName = (name) =>
  name[0] === 'o' && name[1] === 'n' && name.charCodeAt(2) >= 65 && name.charCodeAt(2) <= 90;

/** Monaco's WebWorkerClient: RPC over postMessage with $ methods. */
class WorkerClient {
  constructor(workerPromise, id) {
    this._id = id;
    this._workerPromise = workerPromise;
    this._worker = null;
    this._lastReq = 0;
    this._pending = Object.create(null);
    this._emitters = new Map();
    this._channels = new Map();
    // Monaco's WebWorker posts this first; it wakes the pinned
    // worker entry (editor.worker.js starts on first message).
    this._queue = ['-please-ignore-'];
    workerPromise.then((worker) => {
      this._worker = worker;
      worker.onmessage = (ev) => this._handle(ev.data);
      for (const msg of this._queue) worker.postMessage(msg);
      // Monaco's WebWorker posts this first; it wakes the pinned
    // worker entry (editor.worker.js starts on first message).
    this._queue = ['-please-ignore-'];
    });
    this._onModuleLoaded = this._send('default', '$initialize', [id]).then(() => {});
    this.proxy = new Proxy(Object.create(null), {
      get: (target, name) => {
        if (typeof name === 'string' && !target[name]) {
          if (isEventName(name)) {
            target[name] = this._listen('default', name);
          } else if (name.charCodeAt(0) === 36) {
            target[name] = async (...args) => {
              await this._onModuleLoaded;
              return this._send('default', name, args);
            };
          }
        }
        return target[name];
      },
    });
  }

  setChannel(channel, handler) {
    this._channels.set(channel, handler);
  }

  _post(msg) {
    if (this._worker) this._worker.postMessage(msg);
    else this._queue.push(msg);
  }

  _send(channel, method, args) {
    const req = String(++this._lastReq);
    return new Promise((resolve, reject) => {
      this._pending[req] = { resolve, reject };
      this._post({ vsWorker: this._id, req, channel, method, args, type: 0 });
    });
  }

  _listen(channel, eventName) {
    let req = null;
    const listeners = new Set();
    const event = (listener) => {
      if (!listeners.size) {
        req = String(++this._lastReq);
        this._emitters.set(req, listeners);
        this._post({ vsWorker: this._id, req, channel, eventName, arg: undefined, type: 2 });
      }
      listeners.add(listener);
      return {
        dispose: () => {
          listeners.delete(listener);
          if (!listeners.size && req) {
            this._emitters.delete(req);
            this._post({ vsWorker: this._id, req, type: 4 });
            req = null;
          }
        },
      };
    };
    return event;
  }

  _handle(msg) {
    if (!msg || !msg.vsWorker || msg.vsWorker !== this._id) return;
    if (msg.type === 1) {
      const pending = this._pending[msg.seq];
      if (!pending) return;
      delete this._pending[msg.seq];
      if (msg.err) {
        let err = msg.err;
        if (msg.err.$isError) {
          err = new Error(msg.err.message);
          err.name = msg.err.name;
          err.stack = msg.err.stack;
        }
        pending.reject(err);
      } else {
        pending.resolve(msg.res);
      }
    } else if (msg.type === 0) {
      const channel = this._channels.get(msg.channel);
      const fn = channel && channel[msg.method];
      const result = typeof fn === 'function'
        ? Promise.resolve().then(() => fn.apply(channel, msg.args))
        : Promise.reject(new Error(`Missing method ${msg.method} on main thread channel ${msg.channel}`));
      result.then(
        (res) => this._post({ vsWorker: this._id, seq: msg.req, res, type: 1 }),
        (err) => this._post({
          vsWorker: this._id, seq: msg.req, type: 1,
          err: err instanceof Error
            ? { $isError: true, name: err.name, message: err.message, stack: err.stack }
            : err,
        }),
      );
    } else if (msg.type === 3) {
      const listeners = this._emitters.get(msg.req);
      if (listeners) for (const listener of [...listeners]) listener(msg.event);
    }
  }

  dispose() {
    this._workerPromise.then((worker) => {
      worker.onmessage = null;
      worker.terminate();
    });
  }
}

/** Monaco's WorkerTextModelSyncClient, over Rustaco's model service. */
class ModelSync {
  constructor(proxy, keepIdleModels) {
    this._proxy = proxy;
    this._keepIdleModels = keepIdleModels;
    this._synced = new Map();
    if (!keepIdleModels) {
      this._timer = setInterval(() => this._checkStop(), 30 * 1000);
    }
  }

  ensureSyncedResources(resources, forceLargeModels = false) {
    for (const resource of resources) {
      const url = resource.toString();
      if (!this._synced.has(url)) this._begin(resource, forceLargeModels);
      const entry = this._synced.get(url);
      if (entry) entry.lastUsed = Date.now();
    }
  }

  _begin(resource, forceLargeModels) {
    const model = modelService.getModel(resource);
    if (!model) return;
    if (!forceLargeModels && model.isTooLargeForSyncing()) return;
    const url = resource.toString();
    this._proxy.$acceptNewModel({
      url: model.uri.toString(),
      lines: model.getLinesContent(),
      EOL: model.getEOL(),
      versionId: model.getVersionId(),
    });
    const disposables = [
      model.onDidChangeContent((e) => {
        this._proxy.$acceptModelChanged(url, e);
      }),
      model.onWillDispose(() => this._stop(url)),
    ];
    this._synced.set(url, { disposables, lastUsed: Date.now() });
  }

  _stop(url) {
    const entry = this._synced.get(url);
    if (!entry) return;
    this._synced.delete(url);
    for (const disposable of entry.disposables) disposable.dispose();
    this._proxy.$acceptRemovedModel(url);
  }

  _checkStop() {
    const now = Date.now();
    for (const [url, entry] of [...this._synced]) {
      if (now - entry.lastUsed > 60 * 1000) this._stop(url);
    }
  }

  dispose() {
    if (this._timer) clearInterval(this._timer);
    for (const url of [...this._synced.keys()]) this._stop(url);
  }
}

/**
 * Monaco's MonacoWebWorkerImpl (`editor.createWebWorker`): a worker
 * with model syncing and a foreign-module proxy. `opts.worker` is a
 * Worker (or promise of one); without it the pinned editor worker is
 * created. `opts.createData` is sent to the worker's create function.
 */
export class MonacoWebWorker {
  constructor(opts = {}) {
    this._disposed = false;
    this._host = opts.host || null;
    this._keepIdleModels = opts.keepIdleModels || false;
    const label = opts.label || 'editor';
    let workerPromise = opts.worker
      ? Promise.resolve(opts.worker)
      : createRawWorker(label);
    if (!opts.worker || opts.createData !== undefined) {
      // Monaco's internal createWebWorker handshake: 'ignore' wakes
      // the pinned worker entry, createData is its create() argument.
      const createData = opts.createData;
      workerPromise = workerPromise.then((worker) => {
        worker.postMessage('ignore');
        worker.postMessage(createData);
        return worker;
      });
    }
    this._client = new WorkerClient(workerPromise, ++workerIdPool);
    this._client.setChannel('EditorWorkerHost', {
      $fhr: (method, args) => this._fhr(method, args),
    });
    this._modelSync = null;
    this._createData = opts.createData;
    this._foreignProxy = this._getProxy().then((proxy) => new Proxy({}, {
      get: (target, prop) => {
        if (prop === 'then') return undefined;
        if (typeof prop !== 'string') throw new Error('Not supported');
        return (...args) => proxy.$fmr(prop, args);
      },
    }));
  }

  _fhr(method, args) {
    if (!this._host || typeof this._host[method] !== 'function') {
      return Promise.reject(new Error(
        `Missing method ${method} or missing main thread foreign host.`));
    }
    try {
      return Promise.resolve(this._host[method].apply(this._host, args));
    } catch (e) {
      return Promise.reject(e);
    }
  }

  async _getProxy() {
    const proxy = this._client.proxy;
    await proxy.$ping();
    return proxy;
  }

  /** The raw editor-worker proxy ($computeDiff, $acceptNewModel, …). */
  async _editorProxy() {
    return this._getProxy();
  }

  getProxy() {
    return this._foreignProxy;
  }

  async withSyncedResources(resources) {
    if (this._disposed) throw new Error('Canceled');
    const proxy = await this._getProxy();
    this._modelSync ??= new ModelSync(proxy, this._keepIdleModels);
    this._modelSync.ensureSyncedResources(resources);
    return this.getProxy();
  }

  /** Sync resources and answer the raw proxy (language workers). */
  async _withSyncedRaw(resources) {
    const proxy = await this._getProxy();
    this._modelSync ??= new ModelSync(proxy, this._keepIdleModels);
    this._modelSync.ensureSyncedResources(resources);
    return proxy;
  }

  dispose() {
    this._disposed = true;
    this._modelSync?.dispose();
    this._client.dispose();
  }
}

/** Monaco's `editor.createWebWorker(opts)`. */
export function createWebWorker(opts) {
  return new MonacoWebWorker(opts);
}

/**
 * A bundled language worker (css/html/json/typescript): created lazily
 * on first use, recreated after idle disposal like Monaco's worker
 * managers. `getWorker` answers a function taking model URIs and
 * resolving to the worker's foreign proxy with those models synced.
 */
export function languageWorker(label, createData) {
  let worker = null;
  let idleTimer = null;
  const get = async (...resources) => {
    if (!worker) {
      worker = new MonacoWebWorker({ label, createData: createData() });
    }
    if (idleTimer) clearTimeout(idleTimer);
    idleTimer = setTimeout(() => {
      worker?.dispose();
      worker = null;
    }, 2 * 60 * 1000);
    const proxy = await worker.withSyncedResources(resources.flat());
    return proxy;
  };
  return {
    getWorker: () => Promise.resolve(get),
    dispose() {
      if (idleTimer) clearTimeout(idleTimer);
      worker?.dispose();
      worker = null;
    },
  };
}
