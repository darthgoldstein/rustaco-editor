// The editor worker service (milestone 9): Monaco's
// `EditorWorkerService` (`editor/browser/services/
// editorWorkerService.js`) over the pinned editor worker
// (`web/pinned/vs/editor/editor.worker.js`, vendored unchanged).
// Word-based suggestions, link computation, diff computation and
// minimal format edits run in the worker as Monaco's do, with
// model syncing, the too-large-for-syncing guards, the 1000ms
// minimal-edits timeout and the five-minute idle stop. Monaco's
// editor worker has no tokenization method: tokenization runs on
// the main thread in Monaco, and in Rustaco's core here.

import { modelService } from './model.js';
import { MonacoWebWorker } from './workers.js';

const STOP_WORKER_DELTA_TIME_MS = 5 * 60 * 1000;

function canSyncModel(resource) {
  const model = modelService.getModel(resource);
  if (!model) return false;
  if (model.isTooLargeForSyncing()) return false;
  return true;
}

let worker = null;
let client = null;
let lastWorkerUsedTime = Date.now();
let stopInterval = null;
let emptyCheckScheduled = false;

function stopWorker() {
  worker?.dispose();
  worker = null;
  client = null;
  if (stopInterval) {
    clearInterval(stopInterval);
    stopInterval = null;
  }
}

function checkStopIdleWorker() {
  if (worker && Date.now() - lastWorkerUsedTime > STOP_WORKER_DELTA_TIME_MS) {
    stopWorker();
  }
}

function checkStopEmptyWorker() {
  if (worker && modelService.getModels().length === 0) stopWorker();
}

modelService.onModelRemoved(() => {
  if (worker && !emptyCheckScheduled) {
    emptyCheckScheduled = true;
    setTimeout(() => {
      emptyCheckScheduled = false;
      checkStopEmptyWorker();
    }, 0);
  }
});

/** Monaco's `WorkerManager.withWorker`: the shared editor worker,
 * created on first use. */
function withWorker() {
  lastWorkerUsedTime = Date.now();
  if (!client) {
    worker = new MonacoWebWorker({ label: 'editorWorkerService' });
    stopInterval = setInterval(
      checkStopIdleWorker, Math.round(STOP_WORKER_DELTA_TIME_MS / 2));
    const created = worker;
    client = created._editorProxy().then((proxy) => ({
      proxy,
      async workerWithSyncedResources(resources, forceLargeModels = false) {
        lastWorkerUsedTime = Date.now();
        await created._withSyncedRaw(resources, forceLargeModels);
        return proxy;
      },
      async textualSuggest(resources, leadingWord, wordDefRegExp) {
        const synced = await this.workerWithSyncedResources(resources);
        return synced.$textualSuggest(
          resources.map((r) => r.toString()),
          leadingWord,
          wordDefRegExp.source,
          wordDefRegExp.flags);
      },
    }));
  }
  return client;
}

async function workerWithResources(resources, forceLargeModels = false) {
  const editorWorker = await withWorker();
  return editorWorker.workerWithSyncedResources(resources, forceLargeModels);
}

/** The default link provider's computation (`$computeLinks`). */
export async function computeLinksInWorker(model) {
  if (!canSyncModel(model.uri)) return { links: [] };
  const editorWorker = await workerWithResources([model.uri]);
  const links = await editorWorker.$computeLinks(model.uri.toString());
  return links && { links };
}

/**
 * The word-based completion provider (`WordBasedCompletionItemProvider`
 * over `$textualSuggest`): model selection by the
 * `wordBasedSuggestions` mode, the too-large guard, and
 * `offWithInlineSuggestions` suppression are the caller's; this
 * asks the worker and shapes the suggestions.
 */
export async function textualSuggest(models, leadingWord, wordDefRegExp) {
  const client = await withWorker();
  return client.textualSuggest(models, leadingWord, wordDefRegExp);
}

/** `computeDiff` over the worker, converting its space-efficient
 * result with the pinned diff classes the caller passes in. */
export async function computeDiffInWorker(
  original, modified, options, algorithm, verify, classes) {
  const editorWorker = await workerWithResources(
    [original.uri, modified.uri], true);
  const result = await editorWorker.$computeDiff(
    original.uri.toString(), modified.uri.toString(),
    options, algorithm, verify);
  if (!result) return null;
  const {
    DetailedLineRangeMapping, LineRange, LineRangeMapping, MovedText,
    PinnedRange, RangeMapping,
  } = classes;
  const toLineRangeMappings = (changes) => changes.map((c) =>
    new DetailedLineRangeMapping(
      new LineRange(c[0], c[1]),
      new LineRange(c[2], c[3]),
      c[4]?.map((inner) => new RangeMapping(
        new PinnedRange(inner[0], inner[1], inner[2], inner[3]),
        new PinnedRange(inner[4], inner[5], inner[6], inner[7])))));
  return {
    identical: result.identical,
    quitEarly: result.quitEarly,
    validity: result.validity,
    fallback: result.fallback,
    changes: toLineRangeMappings(result.changes),
    moves: result.moves.map((m) => new MovedText(
      new LineRangeMapping(new LineRange(m[0], m[1]), new LineRange(m[2], m[3])),
      toLineRangeMappings(m[4]))),
  };
}

/**
 * `computeMoreMinimalEdits`: the worker's minimal edits, racing a
 * 1000ms timeout that falls back to the raw edits; a model too
 * large for syncing keeps the raw edits, and no edits stays
 * undefined, as Monaco's service answers.
 */
export async function computeMoreMinimalEdits(model, edits, pretty = false) {
  if (Array.isArray(edits) && edits.length) {
    if (!canSyncModel(model.uri)) return edits;
    const result = workerWithResources([model.uri])
      .then((editorWorker) => editorWorker.$computeMoreMinimalEdits(
        model.uri.toString(), edits, pretty));
    return Promise.race([
      result,
      new Promise((resolve) => setTimeout(() => resolve(edits), 1000)),
    ]);
  }
  return undefined;
}

export { canSyncModel };
