// Language provider registration from the pinned workers
// (milestone 9): Monaco's mode setup for css/less/scss, html/
// handlebars/razor, json and typescript/javascript
// (`languages/features/*/register.js` + `*Mode.js`), the LSP
// adapters (`languages/features/common/lspLanguageFeatures.js`),
// the TypeScript adapters (`typescript/languageFeatures.js`) and
// the worker managers (`*/workerManager.js`), as shell glue over
// the pinned workers in web/workers.js. Providers register on
// first language encounter (`languages.onLanguage`), with the
// language id as selector, in Monaco's registration order, so
// selector scoring and ordering against user providers match.
// `initLanguageProviders` is called by web/rustaco.js with the
// public registration functions, avoiding a circular import.

import { onLanguage } from './languages.js';
import { modelApi, modelService } from './model.js';
import { Range, URI } from './types.js';
import { MonacoWebWorker } from './workers.js';
import {
  css, html, json, setHtmlServiceHook, typescript,
} from './language-defaults.js';

let api = null;

// -- Worker managers ----------------------------------------------------------
// Monaco's WorkerManager per language: the worker is created on
// first use with the defaults' createData, stopped when the
// defaults change, and (except TypeScript) stopped after two
// minutes idle. TypeScript keeps idle models synced, honours
// eager model sync and pushes extra-lib changes to the worker.

const STOP_WHEN_IDLE_FOR = 2 * 60 * 1000;

class WorkerManager {
  constructor(label, defaults, createData, { idle = true, keepIdleModels = false } = {}) {
    this.label = label;
    this.defaults = defaults;
    this.createData = createData;
    this.keepIdleModels = keepIdleModels;
    this.worker = null;
    this.client = null;
    this.lastUsedTime = 0;
    this.idleCheckInterval = idle
      ? window.setInterval(() => this.checkIfIdle(), 30 * 1000)
      : null;
    this.configChangeListener = defaults.onDidChange(() => this.stopWorker());
    this.updateExtraLibsToken = 0;
    this.extraLibsChangeListener = defaults.onDidExtraLibsChange
      ? defaults.onDidExtraLibsChange(() => this.updateExtraLibs())
      : null;
  }

  dispose() {
    if (this.idleCheckInterval) clearInterval(this.idleCheckInterval);
    this.configChangeListener.dispose();
    this.extraLibsChangeListener?.dispose();
    this.stopWorker();
  }

  stopWorker() {
    if (this.worker) {
      this.worker.dispose();
      this.worker = null;
    }
    this.client = null;
  }

  checkIfIdle() {
    if (!this.worker) return;
    if (Date.now() - this.lastUsedTime > STOP_WHEN_IDLE_FOR) this.stopWorker();
  }

  async updateExtraLibs() {
    if (!this.worker) return;
    const myToken = ++this.updateExtraLibsToken;
    const proxy = await this.worker.getProxy();
    if (this.updateExtraLibsToken !== myToken) return;
    proxy.updateExtraLibs(this.defaults.getExtraLibs());
  }

  getClient() {
    this.lastUsedTime = Date.now();
    if (!this.client) {
      this.worker = new MonacoWebWorker({
        label: this.label,
        keepIdleModels: this.keepIdleModels,
        createData: this.createData(),
      });
      const worker = this.worker;
      this.client = (async () => {
        if (this.defaults.getEagerModelSync?.()) {
          return worker.withSyncedResources(
            modelService.getModels()
              .filter((model) => model.getLanguageId() === this.label)
              .map((model) => model.uri));
        }
        return worker.getProxy();
      })();
    }
    return this.client;
  }

  async getLanguageServiceWorker(...resources) {
    const client = await this.getClient();
    if (this.worker) await this.worker.withSyncedResources(resources);
    return client;
  }
}

// -- LSP conversion helpers ---------------------------------------------------

const fromPosition = (position) => (position
  ? { character: position.column - 1, line: position.lineNumber - 1 }
  : undefined);

const fromRange = (range) => (range ? {
  start: { line: range.startLineNumber - 1, character: range.startColumn - 1 },
  end: { line: range.endLineNumber - 1, character: range.endColumn - 1 },
} : undefined);

const toRange = (range) => (range ? new Range(
  range.start.line + 1, range.start.character + 1,
  range.end.line + 1, range.end.character + 1,
) : undefined);

const toTextEdit = (textEdit) => (textEdit
  ? { range: toRange(textEdit.range), text: textEdit.newText }
  : undefined);

const toLocation = (location) => ({
  uri: URI.parse(location.uri),
  range: toRange(location.range),
});

// LSP CompletionItemKind -> Monaco CompletionItemKind, with
// Monaco's adapter default (Property) for the unlisted kinds.
const COMPLETION_KIND = {
  1: 18, 2: 0, 3: 1, 4: 2, 5: 3, 6: 4, 7: 5, 8: 7, 9: 8, 10: 9,
  11: 12, 12: 13, 13: 15, 14: 17, 15: 28, 16: 19, 17: 20, 18: 21,
};
const toCompletionItemKind = (kind) => COMPLETION_KIND[kind] ?? 9;

// LSP SymbolKind -> Monaco SymbolKind, default Function.
const SYMBOL_KIND = {
  1: 0, 2: 1, 3: 2, 4: 3, 5: 4, 6: 5, 7: 6, 8: 7, 9: 8, 10: 9,
  11: 10, 12: 11, 13: 12, 14: 13, 15: 14, 16: 15, 17: 16, 18: 17,
};
const toSymbolKind = (kind) => SYMBOL_KIND[kind] ?? 11;

// LSP DocumentHighlightKind (Text 1, Read 2, Write 3) -> Monaco
// (Text 0, Read 1, Write 2), default Text.
const toDocumentHighlightKind = (kind) => ({ 1: 0, 2: 1, 3: 2 })[kind] ?? 0;

function toMarkdownString(entry) {
  if (typeof entry === 'string') return { value: entry };
  if (entry && typeof entry === 'object' && typeof entry.kind === 'string') {
    if (entry.kind === 'plaintext') {
      return { value: entry.value.replace(/[\\`*_{}[\]()#+\-.!]/g, '\\$&') };
    }
    return { value: entry.value };
  }
  return { value: `\`\`\`${entry.language}\n${entry.value}\n\`\`\`\n` };
}

function toMarkedStringArray(contents) {
  if (!contents) return undefined;
  if (Array.isArray(contents)) return contents.map(toMarkdownString);
  return [toMarkdownString(contents)];
}

function toWorkspaceEdit(edit) {
  if (!edit || !edit.changes) return undefined;
  const resourceEdits = [];
  for (const uri in edit.changes) {
    const parsed = URI.parse(uri);
    for (const e of edit.changes[uri]) {
      resourceEdits.push({
        resource: parsed,
        versionId: undefined,
        textEdit: { range: toRange(e.range), text: e.newText },
      });
    }
  }
  return { edits: resourceEdits };
}

function toDocumentSymbol(symbol) {
  return {
    name: symbol.name,
    detail: symbol.detail ?? '',
    kind: toSymbolKind(symbol.kind),
    range: toRange(symbol.range),
    selectionRange: toRange(symbol.selectionRange),
    tags: symbol.tags ?? [],
    children: (symbol.children ?? []).map(toDocumentSymbol),
  };
}

// -- LSP adapters -------------------------------------------------------------

function completionAdapter(worker, triggerCharacters) {
  return {
    triggerCharacters,
    provideCompletionItems(model, position) {
      const resource = model.uri;
      return worker(resource)
        .then((w) => w.doComplete(resource.toString(), fromPosition(position)))
        .then((info) => {
          if (!info) return undefined;
          const wordInfo = model.getWordUntilPosition(position);
          const wordRange = new Range(
            position.lineNumber, wordInfo.startColumn,
            position.lineNumber, wordInfo.endColumn);
          const items = info.items.map((entry) => {
            const item = {
              label: entry.label,
              insertText: entry.insertText || entry.label,
              sortText: entry.sortText,
              filterText: entry.filterText,
              documentation: entry.documentation,
              detail: entry.detail,
              command: entry.command?.command === 'editor.action.triggerSuggest'
                ? {
                  id: entry.command.command,
                  title: entry.command.title,
                  arguments: entry.command.arguments,
                }
                : undefined,
              range: wordRange,
              kind: toCompletionItemKind(entry.kind),
            };
            if (entry.textEdit) {
              if (entry.textEdit.insert !== undefined
                && entry.textEdit.replace !== undefined) {
                item.range = {
                  insert: toRange(entry.textEdit.insert),
                  replace: toRange(entry.textEdit.replace),
                };
              } else {
                item.range = toRange(entry.textEdit.range);
              }
              item.insertText = entry.textEdit.newText;
            }
            if (entry.additionalTextEdits) {
              item.additionalTextEdits = entry.additionalTextEdits.map(toTextEdit);
            }
            if (entry.insertTextFormat === 2) { // InsertTextFormat.Snippet
              item.insertTextRules = 4; // InsertAsSnippet
            }
            return item;
          });
          return { isIncomplete: info.isIncomplete, suggestions: items };
        });
    },
  };
}

const hoverAdapter = (worker) => ({
  provideHover(model, position) {
    const resource = model.uri;
    return worker(resource)
      .then((w) => w.doHover(resource.toString(), fromPosition(position)))
      .then((info) => (info ? {
        range: toRange(info.range),
        contents: toMarkedStringArray(info.contents),
      } : undefined));
  },
});

const documentHighlightAdapter = (worker) => ({
  provideDocumentHighlights(model, position) {
    const resource = model.uri;
    return worker(resource)
      .then((w) => w.findDocumentHighlights(resource.toString(), fromPosition(position)))
      .then((entries) => entries?.map((entry) => ({
        range: toRange(entry.range),
        kind: toDocumentHighlightKind(entry.kind),
      })));
  },
});

const definitionAdapter = (worker) => ({
  provideDefinition(model, position) {
    const resource = model.uri;
    return worker(resource)
      .then((w) => w.findDefinition(resource.toString(), fromPosition(position)))
      .then((definition) => (definition ? [toLocation(definition)] : undefined));
  },
});

const referenceAdapter = (worker) => ({
  provideReferences(model, position) {
    const resource = model.uri;
    return worker(resource)
      .then((w) => w.findReferences(resource.toString(), fromPosition(position)))
      .then((entries) => entries?.map(toLocation));
  },
});

const renameAdapter = (worker) => ({
  provideRenameEdits(model, position, newName) {
    const resource = model.uri;
    return worker(resource)
      .then((w) => w.doRename(resource.toString(), fromPosition(position), newName))
      .then(toWorkspaceEdit);
  },
});

const documentSymbolAdapter = (worker) => ({
  provideDocumentSymbols(model) {
    const resource = model.uri;
    return worker(resource)
      .then((w) => w.findDocumentSymbols(resource.toString()))
      .then((items) => items?.map((item) => ('children' in item
        ? toDocumentSymbol(item)
        : {
          name: item.name,
          detail: '',
          containerName: item.containerName,
          kind: toSymbolKind(item.kind),
          range: toRange(item.location.range),
          selectionRange: toRange(item.location.range),
          tags: [],
        })));
  },
});

const documentLinkAdapter = (worker) => ({
  provideLinks(model) {
    const resource = model.uri;
    return worker(resource)
      .then((w) => w.findDocumentLinks(resource.toString()))
      .then((items) => (items ? {
        links: items.map((item) => ({ range: toRange(item.range), url: item.target })),
      } : undefined));
  },
});

const fromFormattingOptions = (options) => ({
  tabSize: options.tabSize,
  insertSpaces: options.insertSpaces,
});

const documentFormattingAdapter = (worker) => ({
  provideDocumentFormattingEdits(model, options) {
    const resource = model.uri;
    return worker(resource)
      .then((w) => w.format(resource.toString(), null, fromFormattingOptions(options)))
      .then((edits) => (edits?.length ? edits.map(toTextEdit) : undefined));
  },
});

const documentRangeFormattingAdapter = (worker) => ({
  canFormatMultipleRanges: false,
  provideDocumentRangeFormattingEdits(model, range, options) {
    const resource = model.uri;
    return worker(resource)
      .then((w) => w.format(
        resource.toString(), fromRange(range), fromFormattingOptions(options)))
      .then((edits) => (edits?.length ? edits.map(toTextEdit) : undefined));
  },
});

const documentColorAdapter = (worker) => ({
  provideDocumentColors(model) {
    const resource = model.uri;
    return worker(resource)
      .then((w) => w.findDocumentColors(resource.toString()))
      .then((infos) => infos?.map((item) => ({
        color: item.color,
        range: toRange(item.range),
      })));
  },
  provideColorPresentations(model, info) {
    const resource = model.uri;
    return worker(resource)
      .then((w) => w.getColorPresentations(
        resource.toString(), info.color, fromRange(info.range)))
      .then((presentations) => presentations?.map((presentation) => {
        const item = { label: presentation.label };
        if (presentation.textEdit) item.textEdit = toTextEdit(presentation.textEdit);
        if (presentation.additionalTextEdits) {
          item.additionalTextEdits = presentation.additionalTextEdits.map(toTextEdit);
        }
        return item;
      }));
  },
});

const foldingRangeAdapter = (worker) => ({
  provideFoldingRanges(model, context) {
    const resource = model.uri;
    return worker(resource)
      .then((w) => w.getFoldingRanges(resource.toString(), context))
      .then((ranges) => ranges?.map((range) => {
        const result = { start: range.startLine + 1, end: range.endLine + 1 };
        if (range.kind !== undefined) {
          result.kind = {
            comment: api.FoldingRangeKind.Comment,
            imports: api.FoldingRangeKind.Imports,
            region: api.FoldingRangeKind.Region,
          }[range.kind];
        }
        return result;
      }));
  },
});

const selectionRangeAdapter = (worker) => ({
  provideSelectionRanges(model, positions) {
    const resource = model.uri;
    return worker(resource)
      .then((w) => w.getSelectionRanges(
        resource.toString(), positions.map(fromPosition)))
      .then((selectionRanges) => selectionRanges?.map((selectionRange) => {
        const result = [];
        let current = selectionRange;
        while (current) {
          result.push({ range: toRange(current.range) });
          current = current.parent;
        }
        return result;
      }));
  },
});

// -- Diagnostics --------------------------------------------------------------
// Monaco's DiagnosticsAdapter: validate on model add and 500ms
// after content changes, publish under the language id, clear on
// removal/language change, revalidate on defaults change.

function lspDiagnosticsAdapter(languageId, worker, defaults, extra) {
  const disposables = [];
  const listener = Object.create(null);
  const doValidate = (resource, modeId) => {
    worker(resource)
      .then((w) => w.doValidation(resource.toString()))
      .then((diagnostics) => {
        const markers = diagnostics.map((d) => ({
          // DiagnosticSeverity Error/Warning/Information/Hint.
          severity: ({ 1: 8, 2: 4, 3: 2, 4: 1 })[d.severity] ?? 2,
          startLineNumber: d.range.start.line + 1,
          startColumn: d.range.start.character + 1,
          endLineNumber: d.range.end.line + 1,
          endColumn: d.range.end.character + 1,
          message: d.message,
          code: typeof d.code === 'number' ? String(d.code) : d.code,
          source: d.source,
        }));
        const model = modelService.getModel(resource);
        if (model && model.getLanguageId() === modeId) {
          modelApi.setModelMarkers(model, languageId, markers);
        }
      })
      .then(undefined, (err) => console.error(err));
  };
  const onModelAdd = (model) => {
    const modeId = model.getLanguageId();
    if (modeId !== languageId) return;
    let handle;
    listener[model.uri.toString()] = model.onDidChangeContent(() => {
      window.clearTimeout(handle);
      handle = window.setTimeout(() => doValidate(model.uri, modeId), 500);
    });
    doValidate(model.uri, modeId);
  };
  const onModelRemoved = (model) => {
    modelApi.setModelMarkers(model, languageId, []);
    const uriStr = model.uri.toString();
    if (listener[uriStr]) {
      listener[uriStr].dispose();
      delete listener[uriStr];
    }
    extra?.onModelRemoved?.(model);
  };
  disposables.push(modelService.onModelAdded(onModelAdd));
  disposables.push(modelService.onModelRemoved(onModelRemoved));
  disposables.push(modelService.onModelLanguageChanged((event) => {
    onModelRemoved(event.model);
    onModelAdd(event.model);
  }));
  disposables.push(defaults.onDidChange(() => {
    for (const model of modelService.getModels()) {
      if (model.getLanguageId() === languageId) {
        onModelRemoved(model);
        onModelAdd(model);
      }
    }
  }));
  disposables.push({
    dispose() {
      for (const model of modelService.getModels()) onModelRemoved(model);
      for (const key in listener) listener[key].dispose();
    },
  });
  for (const model of modelService.getModels()) onModelAdd(model);
  return {
    dispose() {
      for (const d of disposables) d?.dispose();
      disposables.length = 0;
    },
  };
}

// -- TypeScript adapters ------------------------------------------------------

function flattenDiagnosticMessageText(diag, newLine, indent = 0) {
  if (typeof diag === 'string') return diag;
  if (diag === undefined) return '';
  let result = '';
  if (indent) {
    result += newLine;
    for (let i = 0; i < indent; i++) result += '  ';
  }
  result += diag.messageText;
  indent++;
  if (diag.next) {
    for (const kid of diag.next) {
      result += flattenDiagnosticMessageText(kid, newLine, indent);
    }
  }
  return result;
}

const displayPartsToString = (displayParts) => (displayParts
  ? displayParts.map((part) => part.text).join('')
  : '');

function tagToString(tag) {
  let tagLabel = `*@${tag.name}*`;
  if (tag.name === 'param' && tag.text) {
    const [paramName, ...rest] = tag.text;
    tagLabel += `\`${paramName.text}\``;
    if (rest.length > 0) tagLabel += ` — ${rest.map((r) => r.text).join(' ')}`;
  } else if (Array.isArray(tag.text)) {
    tagLabel += ` — ${tag.text.map((r) => r.text).join(' ')}`;
  } else if (tag.text) {
    tagLabel += ` — ${tag.text}`;
  }
  return tagLabel;
}

const textSpanToRange = (model, span) => {
  const p1 = model.getPositionAt(span.start);
  const p2 = model.getPositionAt(span.start + span.length);
  return {
    startLineNumber: p1.lineNumber,
    startColumn: p1.column,
    endLineNumber: p2.lineNumber,
    endColumn: p2.column,
  };
};

/** Monaco's LibFiles: definition/reference/rename targets in lib
 * or extra-lib files get models created for them. */
class LibFiles {
  constructor(worker, defaults) {
    this.worker = worker;
    this.defaults = defaults;
    this.libFiles = {};
    this.hasFetchedLibFiles = false;
    this.fetchLibFilesPromise = null;
  }

  isLibFile(uri) {
    if (!uri) return false;
    // Monaco checks the path against its lib file set
    // (`lib/lib.index.js`); the worker's getLibFiles answers the
    // same set, fetched before this is consulted for creation.
    return uri.path.indexOf('/lib.') === 0
      && (!this.hasFetchedLibFiles || !!this.libFiles[uri.path.slice(1)]);
  }

  getOrCreateModel(fileName) {
    const uri = URI.parse(fileName);
    const model = modelService.getModel(uri);
    if (model) return model;
    if (this.isLibFile(uri) && this.hasFetchedLibFiles
      && this.libFiles[uri.path.slice(1)] !== undefined) {
      return modelService.createModel(
        this.libFiles[uri.path.slice(1)], 'typescript', uri);
    }
    const matchedLibFile = typescript.typescriptDefaults.getExtraLibs()[fileName];
    if (matchedLibFile) {
      return modelService.createModel(matchedLibFile.content, 'typescript', uri);
    }
    return null;
  }

  async fetchLibFilesIfNecessary(uris) {
    if (!uris.some((uri) => this.isLibFile(uri))) return;
    if (!this.fetchLibFilesPromise) {
      this.fetchLibFilesPromise = this.worker()
        .then((w) => w.getLibFiles())
        .then((libFiles) => {
          this.hasFetchedLibFiles = true;
          this.libFiles = libFiles;
        });
    }
    await this.fetchLibFilesPromise;
  }
}

const TS_KIND = {
  'primitive type': 17, keyword: 17, var: 4, 'local var': 4,
  property: 3, getter: 3, setter: 3, function: 1, method: 1,
  construct: 1, call: 1, index: 1, enum: 15, module: 8, class: 5,
  interface: 7, warning: 20,
};

function tsSuggestAdapter(worker) {
  return {
    triggerCharacters: ['.'],
    async provideCompletionItems(model, position) {
      const wordInfo = model.getWordUntilPosition(position);
      const wordRange = new Range(
        position.lineNumber, wordInfo.startColumn,
        position.lineNumber, wordInfo.endColumn);
      const resource = model.uri;
      const offset = model.getOffsetAt(position);
      const w = await worker(resource);
      if (model.isDisposed()) return undefined;
      const info = await w.getCompletionsAtPosition(resource.toString(), offset);
      if (!info || model.isDisposed()) return undefined;
      const suggestions = info.entries.map((entry) => {
        let range = wordRange;
        if (entry.replacementSpan) {
          const p1 = model.getPositionAt(entry.replacementSpan.start);
          const p2 = model.getPositionAt(
            entry.replacementSpan.start + entry.replacementSpan.length);
          range = new Range(p1.lineNumber, p1.column, p2.lineNumber, p2.column);
        }
        const tags = [];
        if (entry.kindModifiers !== undefined
          && entry.kindModifiers.indexOf('deprecated') !== -1) {
          tags.push(1); // CompletionItemTag.Deprecated
        }
        return {
          uri: resource,
          position,
          offset,
          range,
          label: entry.name,
          insertText: entry.name,
          sortText: entry.sortText,
          kind: TS_KIND[entry.kind] ?? 9,
          tags,
        };
      });
      return { suggestions };
    },
    async resolveCompletionItem(item) {
      const resource = item.uri;
      const w = await worker(resource);
      const details = await w.getCompletionEntryDetails(
        resource.toString(), item.offset, item.label);
      if (!details) return item;
      let documentationString = displayPartsToString(details.documentation);
      if (details.tags) {
        for (const tag of details.tags) {
          documentationString += `\n\n${tagToString(tag)}`;
        }
      }
      return {
        uri: resource,
        position: item.position,
        label: details.name,
        kind: TS_KIND[details.kind] ?? 9,
        detail: displayPartsToString(details.displayParts),
        documentation: { value: documentationString },
      };
    },
  };
}

function tsSignatureHelpAdapter(worker) {
  const toTriggerReason = (context) => {
    switch (context.triggerKind) {
      case 2: // TriggerCharacter
        if (context.triggerCharacter) {
          return context.isRetrigger
            ? { kind: 'retrigger', triggerCharacter: context.triggerCharacter }
            : { kind: 'characterTyped', triggerCharacter: context.triggerCharacter };
        }
        return { kind: 'invoked' };
      case 3: // ContentChange
        return context.isRetrigger ? { kind: 'retrigger' } : { kind: 'invoked' };
      default:
        return { kind: 'invoked' };
    }
  };
  return {
    signatureHelpTriggerCharacters: ['(', ','],
    async provideSignatureHelp(model, position, token, context) {
      const resource = model.uri;
      const offset = model.getOffsetAt(position);
      const w = await worker(resource);
      if (model.isDisposed()) return undefined;
      const info = await w.getSignatureHelpItems(resource.toString(), offset, {
        triggerReason: toTriggerReason(context),
      });
      if (!info || model.isDisposed()) return undefined;
      const ret = {
        activeSignature: info.selectedItemIndex,
        activeParameter: info.argumentIndex,
        signatures: [],
      };
      for (const item of info.items) {
        const signature = {
          label: '',
          parameters: [],
          documentation: { value: displayPartsToString(item.documentation) },
        };
        signature.label += displayPartsToString(item.prefixDisplayParts);
        item.parameters.forEach((p, i, a) => {
          const label = displayPartsToString(p.displayParts);
          signature.parameters.push({
            label,
            documentation: { value: displayPartsToString(p.documentation) },
          });
          signature.label += label;
          if (i < a.length - 1) {
            signature.label += displayPartsToString(item.separatorDisplayParts);
          }
        });
        signature.label += displayPartsToString(item.suffixDisplayParts);
        ret.signatures.push(signature);
      }
      return { value: ret, dispose() {} };
    },
  };
}

const tsHoverAdapter = (worker) => ({
  async provideHover(model, position) {
    const resource = model.uri;
    const offset = model.getOffsetAt(position);
    const w = await worker(resource);
    if (model.isDisposed()) return undefined;
    const info = await w.getQuickInfoAtPosition(resource.toString(), offset);
    if (!info || model.isDisposed()) return undefined;
    const documentation = displayPartsToString(info.documentation);
    const tags = info.tags ? info.tags.map(tagToString).join('  \n\n') : '';
    const contents = displayPartsToString(info.displayParts);
    return {
      range: textSpanToRange(model, info.textSpan),
      contents: [
        { value: `\`\`\`typescript\n${contents}\n\`\`\`\n` },
        { value: documentation + (tags ? `\n\n${tags}` : '') },
      ],
    };
  },
});

const tsHighlightAdapter = (worker) => ({
  async provideDocumentHighlights(model, position) {
    const resource = model.uri;
    const offset = model.getOffsetAt(position);
    const w = await worker(resource);
    if (model.isDisposed()) return undefined;
    const entries = await w.getDocumentHighlights(
      resource.toString(), offset, [resource.toString()]);
    if (!entries || model.isDisposed()) return undefined;
    return entries.flatMap((entry) => entry.highlightSpans.map((span) => ({
      range: textSpanToRange(model, span.textSpan),
      kind: span.kind === 'writtenReference' ? 2 : 0,
    })));
  },
});

function tsLocationsAdapter(worker, libFiles, method) {
  return async (model, position) => {
    const resource = model.uri;
    const offset = model.getOffsetAt(position);
    const w = await worker(resource);
    if (model.isDisposed()) return undefined;
    const entries = await w[method](resource.toString(), offset);
    if (!entries || model.isDisposed()) return undefined;
    await libFiles.fetchLibFilesIfNecessary(
      entries.map((entry) => URI.parse(entry.fileName)));
    if (model.isDisposed()) return undefined;
    const result = [];
    for (const entry of entries) {
      const refModel = libFiles.getOrCreateModel(entry.fileName);
      if (refModel) {
        result.push({
          uri: refModel.uri,
          range: textSpanToRange(refModel, entry.textSpan),
        });
      }
    }
    return result;
  };
}

const OUTLINE_KIND = {
  module: 1, class: 4, enum: 9, interface: 10, method: 5,
  property: 6, getter: 6, setter: 6, var: 12, const: 12,
  'local var': 12, function: 11, 'local function': 11,
};

const tsOutlineAdapter = (worker) => ({
  async provideDocumentSymbols(model) {
    const resource = model.uri;
    const w = await worker(resource);
    if (model.isDisposed()) return undefined;
    const root = await w.getNavigationTree(resource.toString());
    if (!root || model.isDisposed()) return undefined;
    const convert = (item, containerLabel) => ({
      name: item.text,
      detail: '',
      kind: OUTLINE_KIND[item.kind] || 12,
      range: textSpanToRange(model, item.spans[0]),
      selectionRange: textSpanToRange(model, item.spans[0]),
      tags: [],
      children: item.childItems?.map((child) => convert(child, item.text)),
      containerName: containerLabel,
    });
    return root.childItems ? root.childItems.map((item) => convert(item)) : [];
  },
});

const tsFormatOptions = (options) => ({
  ConvertTabsToSpaces: options.insertSpaces,
  TabSize: options.tabSize,
  IndentSize: options.tabSize,
  IndentStyle: 2, // Smart
  NewLineCharacter: '\n',
  InsertSpaceAfterCommaDelimiter: true,
  InsertSpaceAfterSemicolonInForStatements: true,
  InsertSpaceBeforeAndAfterBinaryOperators: true,
  InsertSpaceAfterKeywordsInControlFlowStatements: true,
  InsertSpaceAfterFunctionKeywordForAnonymousFunctions: true,
  InsertSpaceAfterOpeningAndBeforeClosingNonemptyParenthesis: false,
  InsertSpaceAfterOpeningAndBeforeClosingNonemptyBrackets: false,
  InsertSpaceAfterOpeningAndBeforeClosingTemplateStringBraces: false,
  PlaceOpenBraceOnNewLineForControlBlocks: false,
  PlaceOpenBraceOnNewLineForFunctions: false,
});

const tsTextChange = (model, change) => ({
  text: change.newText,
  range: textSpanToRange(model, change.span),
});

const tsRangeFormatAdapter = (worker) => ({
  canFormatMultipleRanges: false,
  async provideDocumentRangeFormattingEdits(model, range, options) {
    const resource = model.uri;
    const startOffset = model.getOffsetAt({
      lineNumber: range.startLineNumber, column: range.startColumn,
    });
    const endOffset = model.getOffsetAt({
      lineNumber: range.endLineNumber, column: range.endColumn,
    });
    const w = await worker(resource);
    if (model.isDisposed()) return undefined;
    const edits = await w.getFormattingEditsForRange(
      resource.toString(), startOffset, endOffset, tsFormatOptions(options));
    if (!edits || model.isDisposed()) return undefined;
    return edits.map((edit) => tsTextChange(model, edit));
  },
});

const tsOnTypeFormatAdapter = (worker) => ({
  autoFormatTriggerCharacters: [';', '}', '\n'],
  async provideOnTypeFormattingEdits(model, position, ch, options) {
    const resource = model.uri;
    const offset = model.getOffsetAt(position);
    const w = await worker(resource);
    if (model.isDisposed()) return undefined;
    const edits = await w.getFormattingEditsAfterKeystroke(
      resource.toString(), offset, ch, tsFormatOptions(options));
    if (!edits || model.isDisposed()) return undefined;
    return edits.map((edit) => tsTextChange(model, edit));
  },
});

const tsCodeActionAdapter = (worker) => ({
  async provideCodeActions(model, range, context) {
    const resource = model.uri;
    const start = model.getOffsetAt({
      lineNumber: range.startLineNumber, column: range.startColumn,
    });
    const end = model.getOffsetAt({
      lineNumber: range.endLineNumber, column: range.endColumn,
    });
    const formatOptions = tsFormatOptions(model.getOptions());
    const errorCodes = context.markers
      .filter((m) => m.code).map((m) => m.code).map(Number);
    const w = await worker(resource);
    if (model.isDisposed()) return undefined;
    const codeFixes = await w.getCodeFixesAtPosition(
      resource.toString(), start, end, errorCodes, formatOptions);
    if (!codeFixes || model.isDisposed()) {
      return { actions: [], dispose: () => {} };
    }
    const actions = codeFixes
      .filter((fix) => fix.changes.filter((change) => change.isNewFile).length === 0)
      .map((fix) => {
        const edits = [];
        for (const change of fix.changes) {
          for (const textChange of change.textChanges) {
            edits.push({
              resource: model.uri,
              versionId: undefined,
              textEdit: {
                range: textSpanToRange(model, textChange.span),
                text: textChange.newText,
              },
            });
          }
        }
        return {
          title: fix.description,
          edit: { edits },
          diagnostics: context.markers,
          kind: 'quickfix',
        };
      });
    return { actions, dispose: () => {} };
  },
});

function tsRenameAdapter(worker, libFiles) {
  return {
    async provideRenameEdits(model, position, newName) {
      const resource = model.uri;
      const fileName = resource.toString();
      const offset = model.getOffsetAt(position);
      const w = await worker(resource);
      if (model.isDisposed()) return undefined;
      const renameInfo = await w.getRenameInfo(fileName, offset, {
        allowRenameOfImportPath: false,
      });
      if (renameInfo.canRename === false) {
        return { edits: [], rejectReason: renameInfo.localizedErrorMessage };
      }
      if (renameInfo.fileToRename !== undefined) {
        throw new Error('Renaming files is not supported.');
      }
      const renameLocations = await w.findRenameLocations(
        fileName, offset, false, false, false);
      if (!renameLocations || model.isDisposed()) return undefined;
      const edits = [];
      for (const renameLocation of renameLocations) {
        const refModel = libFiles.getOrCreateModel(renameLocation.fileName);
        if (refModel) {
          edits.push({
            resource: refModel.uri,
            versionId: undefined,
            textEdit: {
              range: textSpanToRange(refModel, renameLocation.textSpan),
              text: newName,
            },
          });
        } else {
          throw new Error(`Unknown file ${renameLocation.fileName}.`);
        }
      }
      return { edits };
    },
  };
}

const tsInlayHintsAdapter = (worker) => ({
  async provideInlayHints(model, range) {
    const resource = model.uri;
    const start = model.getOffsetAt({
      lineNumber: range.startLineNumber, column: range.startColumn,
    });
    const end = model.getOffsetAt({
      lineNumber: range.endLineNumber, column: range.endColumn,
    });
    const w = await worker(resource);
    if (model.isDisposed()) return null;
    const tsHints = await w.provideInlayHints(resource.toString(), start, end);
    const hints = tsHints.map((hint) => ({
      ...hint,
      label: hint.text,
      position: model.getPositionAt(hint.position),
      kind: hint.kind === 'Parameter' ? 2 : 1,
    }));
    return { hints, dispose: () => {} };
  },
});

function tsDiagnosticsAdapter(libFiles, defaults, selector, worker) {
  const disposables = [];
  const listener = Object.create(null);
  const convertDiagnostics = (model, diag) => {
    const diagStart = diag.start || 0;
    const diagLength = diag.length || 1;
    const start = model.getPositionAt(diagStart);
    const end = model.getPositionAt(diagStart + diagLength);
    const tags = [];
    if (diag.reportsUnnecessary) tags.push(1); // MarkerTag.Unnecessary
    if (diag.reportsDeprecated) tags.push(2); // MarkerTag.Deprecated
    const relatedInformation = [];
    for (const info of diag.relatedInformation ?? []) {
      let relatedResource = model;
      if (info.file) {
        relatedResource = libFiles.getOrCreateModel(info.file.fileName);
      }
      if (!relatedResource) continue;
      const infoStart = info.start || 0;
      const infoLength = info.length || 1;
      const infoStartPos = relatedResource.getPositionAt(infoStart);
      const infoEndPos = relatedResource.getPositionAt(infoStart + infoLength);
      relatedInformation.push({
        resource: relatedResource.uri,
        startLineNumber: infoStartPos.lineNumber,
        startColumn: infoStartPos.column,
        endLineNumber: infoEndPos.lineNumber,
        endColumn: infoEndPos.column,
        message: flattenDiagnosticMessageText(info.messageText, '\n'),
      });
    }
    return {
      // DiagnosticCategory Warning/Error/Suggestion/Message.
      severity: ({ 0: 4, 1: 8, 2: 1, 3: 2 })[diag.category] ?? 2,
      startLineNumber: start.lineNumber,
      startColumn: start.column,
      endLineNumber: end.lineNumber,
      endColumn: end.column,
      message: flattenDiagnosticMessageText(diag.messageText, '\n'),
      code: diag.code.toString(),
      tags,
      relatedInformation,
    };
  };
  const doValidate = async (model) => {
    const w = await worker(model.uri);
    if (model.isDisposed()) return;
    const { noSyntaxValidation, noSemanticValidation, noSuggestionDiagnostics } =
      defaults.getDiagnosticsOptions();
    const promises = [];
    if (!noSyntaxValidation) {
      promises.push(w.getSyntacticDiagnostics(model.uri.toString()));
    }
    if (!noSemanticValidation) {
      promises.push(w.getSemanticDiagnostics(model.uri.toString()));
    }
    if (!noSuggestionDiagnostics) {
      promises.push(w.getSuggestionDiagnostics(model.uri.toString()));
    }
    const allDiagnostics = await Promise.all(promises);
    if (!allDiagnostics || model.isDisposed()) return;
    const diagnostics = allDiagnostics
      .reduce((p, c) => c.concat(p), [])
      .filter((d) => (defaults.getDiagnosticsOptions().diagnosticCodesToIgnore || [])
        .indexOf(d.code) === -1);
    const relatedUris = diagnostics
      .flatMap((d) => d.relatedInformation || [])
      .map((info) => (info.file ? URI.parse(info.file.fileName) : null));
    await libFiles.fetchLibFilesIfNecessary(relatedUris);
    if (model.isDisposed()) return;
    modelApi.setModelMarkers(
      model, selector, diagnostics.map((d) => convertDiagnostics(model, d)));
  };
  const onModelAdd = (model) => {
    if (model.getLanguageId() !== selector) return;
    const maybeValidate = () => {
      const { onlyVisible } = defaults.getDiagnosticsOptions();
      if (!onlyVisible || model.isAttachedToEditor()) doValidate(model);
    };
    let handle;
    const changeSubscription = model.onDidChangeContent(() => {
      clearTimeout(handle);
      handle = window.setTimeout(maybeValidate, 500);
    });
    const visibleSubscription = model.onDidChangeAttached(() => {
      const { onlyVisible } = defaults.getDiagnosticsOptions();
      if (onlyVisible) {
        if (model.isAttachedToEditor()) maybeValidate();
        else modelApi.setModelMarkers(model, selector, []);
      }
    });
    listener[model.uri.toString()] = {
      dispose() {
        changeSubscription.dispose();
        visibleSubscription.dispose();
        clearTimeout(handle);
      },
    };
    maybeValidate();
  };
  const onModelRemoved = (model) => {
    modelApi.setModelMarkers(model, selector, []);
    const key = model.uri.toString();
    if (listener[key]) {
      listener[key].dispose();
      delete listener[key];
    }
  };
  disposables.push(modelService.onModelAdded(onModelAdd));
  disposables.push(modelService.onModelRemoved(onModelRemoved));
  disposables.push(modelService.onModelLanguageChanged((event) => {
    onModelRemoved(event.model);
    onModelAdd(event.model);
  }));
  disposables.push({
    dispose() {
      for (const model of modelService.getModels()) onModelRemoved(model);
    },
  });
  const recomputeDiagnostics = () => {
    for (const model of modelService.getModels()) {
      onModelRemoved(model);
      onModelAdd(model);
    }
  };
  disposables.push(defaults.onDidChange(recomputeDiagnostics));
  disposables.push(defaults.onDidExtraLibsChange(recomputeDiagnostics));
  for (const model of modelService.getModels()) onModelAdd(model);
  return {
    dispose() {
      for (const d of disposables) d?.dispose();
      disposables.length = 0;
    },
  };
}

// -- Mode setup ---------------------------------------------------------------

function disposeAll(disposables) {
  while (disposables.length) disposables.pop().dispose();
}

/** Registers the providers `spec` enables, in Monaco's order.
 * Each entry: [modeConfiguration key, register function]. */
function registerEnabled(defaults, providers, spec) {
  disposeAll(providers);
  const { modeConfiguration } = defaults;
  for (const [key, register] of spec) {
    if (modeConfiguration[key]) providers.push(register());
  }
}

function setupCssMode(defaults) {
  const disposables = [];
  const providers = [];
  const client = new WorkerManager(defaults.languageId, defaults, () => ({
    options: defaults.options,
    languageId: defaults.languageId,
  }));
  disposables.push(client);
  const worker = (...uris) => client.getLanguageServiceWorker(...uris);
  const languageId = defaults.languageId;
  registerEnabled(defaults, providers, [
    ['completionItems', () => api.registerCompletionItemProvider(
      languageId, completionAdapter(worker, ['/', '-', ':']))],
    ['hovers', () => api.registerHoverProvider(languageId, hoverAdapter(worker))],
    ['documentHighlights', () => api.registerDocumentHighlightProvider(
      languageId, documentHighlightAdapter(worker))],
    ['definitions', () => api.registerDefinitionProvider(
      languageId, definitionAdapter(worker))],
    ['references', () => api.registerReferenceProvider(
      languageId, referenceAdapter(worker))],
    ['documentSymbols', () => api.registerDocumentSymbolProvider(
      languageId, documentSymbolAdapter(worker))],
    ['rename', () => api.registerRenameProvider(languageId, renameAdapter(worker))],
    ['colors', () => api.registerColorProvider(
      languageId, documentColorAdapter(worker))],
    ['foldingRanges', () => api.registerFoldingRangeProvider(
      languageId, foldingRangeAdapter(worker))],
    ['diagnostics', () => lspDiagnosticsAdapter(languageId, worker, defaults)],
    ['selectionRanges', () => api.registerSelectionRangeProvider(
      languageId, selectionRangeAdapter(worker))],
    ['documentFormattingEdits', () => api.registerDocumentFormattingEditProvider(
      languageId, documentFormattingAdapter(worker))],
    ['documentRangeFormattingEdits', () => api.registerDocumentRangeFormattingEditProvider(
      languageId, documentRangeFormattingAdapter(worker))],
  ]);
  disposables.push({ dispose: () => disposeAll(providers) });
  return { dispose: () => disposeAll(disposables) };
}

function setupHtmlMode(defaults) {
  const disposables = [];
  const providers = [];
  const client = new WorkerManager(defaults.languageId, defaults, () => ({
    languageSettings: defaults.options,
    languageId: defaults.languageId,
  }));
  disposables.push(client);
  const worker = (...uris) => client.getLanguageServiceWorker(...uris);
  const languageId = defaults.languageId;
  // Monaco's html mode registers no diagnostics adapter, despite
  // the mode configuration's `diagnostics` flag.
  registerEnabled(defaults, providers, [
    ['completionItems', () => api.registerCompletionItemProvider(
      languageId, completionAdapter(worker, ['.', ':', '<', '"', '=', '/']))],
    ['hovers', () => api.registerHoverProvider(languageId, hoverAdapter(worker))],
    ['documentHighlights', () => api.registerDocumentHighlightProvider(
      languageId, documentHighlightAdapter(worker))],
    ['links', () => api.registerLinkProvider(
      languageId, documentLinkAdapter(worker))],
    ['documentSymbols', () => api.registerDocumentSymbolProvider(
      languageId, documentSymbolAdapter(worker))],
    ['rename', () => api.registerRenameProvider(languageId, renameAdapter(worker))],
    ['foldingRanges', () => api.registerFoldingRangeProvider(
      languageId, foldingRangeAdapter(worker))],
    ['selectionRanges', () => api.registerSelectionRangeProvider(
      languageId, selectionRangeAdapter(worker))],
    ['documentFormattingEdits', () => api.registerDocumentFormattingEditProvider(
      languageId, documentFormattingAdapter(worker))],
    ['documentRangeFormattingEdits', () => api.registerDocumentRangeFormattingEditProvider(
      languageId, documentRangeFormattingAdapter(worker))],
  ]);
  disposables.push({ dispose: () => disposeAll(providers) });
  return { dispose: () => disposeAll(disposables) };
}

const JSON_RICH_EDIT_CONFIGURATION = {
  wordPattern: /(-?\d*\.\d\w*)|([^\[\{\]\}\:\"\,\s]+)/g,
  comments: { lineComment: '//', blockComment: ['/*', '*/'] },
  brackets: [['{', '}'], ['[', ']']],
  autoClosingPairs: [
    { open: '{', close: '}', notIn: ['string'] },
    { open: '[', close: ']', notIn: ['string'] },
    { open: '"', close: '"', notIn: ['string'] },
  ],
};

let jsonWorkerFn = null;

function setupJsonMode(defaults) {
  const disposables = [];
  const providers = [];
  const client = new WorkerManager(defaults.languageId, defaults, () => ({
    languageSettings: defaults.diagnosticsOptions,
    languageId: defaults.languageId,
    enableSchemaRequest: defaults.diagnosticsOptions.enableSchemaRequest,
  }));
  disposables.push(client);
  const worker = (...uris) => client.getLanguageServiceWorker(...uris);
  jsonWorkerFn = worker;
  const languageId = defaults.languageId;
  const registerProviders = () => {
    registerEnabled(defaults, providers, [
      ['documentFormattingEdits', () => api.registerDocumentFormattingEditProvider(
        languageId, documentFormattingAdapter(worker))],
      ['documentRangeFormattingEdits', () => api.registerDocumentRangeFormattingEditProvider(
        languageId, documentRangeFormattingAdapter(worker))],
      ['completionItems', () => api.registerCompletionItemProvider(
        languageId, completionAdapter(worker, [' ', ':', '"']))],
      ['hovers', () => api.registerHoverProvider(languageId, hoverAdapter(worker))],
      ['documentSymbols', () => api.registerDocumentSymbolProvider(
        languageId, documentSymbolAdapter(worker))],
      // `tokens`: Monaco installs its JSON tokenization support;
      // Rustaco's core tokenizes JSON with the same ported
      // tokenizer (json_tokens.rs), so there is nothing to
      // install. Toggling it off is recorded in the plan.
      ['colors', () => api.registerColorProvider(
        languageId, documentColorAdapter(worker))],
      ['foldingRanges', () => api.registerFoldingRangeProvider(
        languageId, foldingRangeAdapter(worker))],
      ['diagnostics', () => lspDiagnosticsAdapter(languageId, worker, defaults, {
        onModelRemoved: (model) => {
          worker().then((w) => w.resetSchema(model.uri.toString()));
        },
      })],
      ['selectionRanges', () => api.registerSelectionRangeProvider(
        languageId, selectionRangeAdapter(worker))],
    ]);
  };
  registerProviders();
  disposables.push(api.setLanguageConfiguration(
    defaults.languageId, JSON_RICH_EDIT_CONFIGURATION));
  let modeConfiguration = defaults.modeConfiguration;
  disposables.push(defaults.onDidChange((newDefaults) => {
    if (newDefaults.modeConfiguration !== modeConfiguration) {
      modeConfiguration = newDefaults.modeConfiguration;
      registerProviders();
    }
  }));
  disposables.push({ dispose: () => disposeAll(providers) });
  return { dispose: () => disposeAll(disposables) };
}

function setupTypeScriptMode(defaults, modeId) {
  const providers = [];
  const client = new WorkerManager(modeId, defaults, () => ({
    compilerOptions: defaults.getCompilerOptions(),
    extraLibs: defaults.getExtraLibs(),
    customWorkerPath: defaults.workerOptions.customWorkerPath,
    inlayHintsOptions: defaults.inlayHintsOptions,
  }), { idle: false, keepIdleModels: true });
  const worker = (...uris) => client.getLanguageServiceWorker(...uris);
  const libFiles = new LibFiles(worker, defaults);
  registerEnabled(defaults, providers, [
    ['completionItems', () => api.registerCompletionItemProvider(
      modeId, tsSuggestAdapter(worker))],
    ['signatureHelp', () => api.registerSignatureHelpProvider(
      modeId, tsSignatureHelpAdapter(worker))],
    ['hovers', () => api.registerHoverProvider(modeId, tsHoverAdapter(worker))],
    ['documentHighlights', () => api.registerDocumentHighlightProvider(
      modeId, tsHighlightAdapter(worker))],
    ['definitions', () => api.registerDefinitionProvider(modeId, {
      provideDefinition: tsLocationsAdapter(
        worker, libFiles, 'getDefinitionAtPosition'),
    })],
    ['references', () => api.registerReferenceProvider(modeId, {
      provideReferences: tsLocationsAdapter(
        worker, libFiles, 'getReferencesAtPosition'),
    })],
    ['documentSymbols', () => api.registerDocumentSymbolProvider(
      modeId, tsOutlineAdapter(worker))],
    ['rename', () => api.registerRenameProvider(
      modeId, tsRenameAdapter(worker, libFiles))],
    ['documentRangeFormattingEdits', () => api.registerDocumentRangeFormattingEditProvider(
      modeId, tsRangeFormatAdapter(worker))],
    ['onTypeFormattingEdits', () => api.registerOnTypeFormattingEditProvider(
      modeId, tsOnTypeFormatAdapter(worker))],
    ['codeActions', () => api.registerCodeActionProvider(
      modeId, tsCodeActionAdapter(worker))],
    ['inlayHints', () => api.registerInlayHintsProvider(
      modeId, tsInlayHintsAdapter(worker))],
    ['diagnostics', () => tsDiagnosticsAdapter(libFiles, defaults, modeId, worker)],
  ]);
  return worker;
}

let typeScriptWorkerFn = null;
let javaScriptWorkerFn = null;

/**
 * Wires mode setup on language encounter and the public worker
 * getters. The getters reject until the language is encountered,
 * as Monaco's do (`JSON not registered!` and friends).
 */
export function initLanguageProviders(registrationApi) {
  api = registrationApi;
  onLanguage('less', () => setupCssMode(css.lessDefaults));
  onLanguage('scss', () => setupCssMode(css.scssDefaults));
  onLanguage('css', () => setupCssMode(css.cssDefaults));
  const setupHtmlService = (service) => {
    service._setup = () => setupHtmlMode(service.defaults);
  };
  setupHtmlService(html.htmlLanguageService);
  setupHtmlService(html.handlebarLanguageService);
  setupHtmlService(html.razorLanguageService);
  setHtmlServiceHook(setupHtmlService);
  onLanguage('json', () => setupJsonMode(json.jsonDefaults));
  onLanguage('typescript', () => {
    typeScriptWorkerFn = setupTypeScriptMode(
      typescript.typescriptDefaults, 'typescript');
  });
  onLanguage('javascript', () => {
    javaScriptWorkerFn = setupTypeScriptMode(
      typescript.javascriptDefaults, 'javascript');
  });
  json.getWorker = () => (jsonWorkerFn
    ? Promise.resolve(jsonWorkerFn)
    : Promise.reject('JSON not registered!'));
  typescript.getTypeScriptWorker = () => (typeScriptWorkerFn
    ? Promise.resolve(typeScriptWorkerFn)
    : Promise.reject('TypeScript not registered!'));
  typescript.getJavaScriptWorker = () => (javaScriptWorkerFn
    ? Promise.resolve(javaScriptWorkerFn)
    : Promise.reject('JavaScript not registered!'));
}
