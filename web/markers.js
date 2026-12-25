// Monaco's markers: the service that keeps them for all models (`markerService.js`) and the decorations that show them in
// a model (`markerDecorationsService.js`).

import { MarkerSeverity, MarkerTag, MinimapPosition, OverviewRulerLane } from './enums.js';
import { MicrotaskEmitter } from './events.js';
import { Range, URI } from './types.js';

function toMarker(owner, resource, data) {
  const { code, severity, message, source, relatedInformation, modelVersionId, tags, origin } = data;
  if (!message) return undefined;
  const startLineNumber = data.startLineNumber > 0 ? data.startLineNumber : 1;
  const startColumn = data.startColumn > 0 ? data.startColumn : 1;
  const endLineNumber = data.endLineNumber >= startLineNumber ? data.endLineNumber : startLineNumber;
  const endColumn = data.endColumn > 0 ? data.endColumn : startColumn;
  return {
    resource, owner, code, severity, message, source, startLineNumber, startColumn, endLineNumber, endColumn,
    relatedInformation, modelVersionId, tags, origin,
  };
}

export class MarkerService {
  // The markers of each resource by owner, and those of each owner by resource. Both keep the order they came in.
  #byResource = new Map();
  #byOwner = new Map();
  #changed = new MicrotaskEmitter((all) => {
    const resources = new Map();
    // A resource keeps its first place, and its last object.
    for (const uri of all.flat()) resources.set(uri.toString(), uri);
    return [...resources.values()];
  });

  get onMarkerChanged() {
    return this.#changed.event;
  }

  #set(resource, owner, markers) {
    const key = resource.toString();
    if (!this.#byResource.has(key)) this.#byResource.set(key, new Map());
    this.#byResource.get(key).set(owner, markers);
    if (!this.#byOwner.has(owner)) this.#byOwner.set(owner, new Map());
    this.#byOwner.get(owner).set(key, markers);
  }

  #delete(resource, owner) {
    const key = resource.toString();
    const removed = !!this.#byResource.get(key)?.delete(owner);
    if (this.#byResource.get(key)?.size === 0) this.#byResource.delete(key);
    this.#byOwner.get(owner)?.delete(key);
    if (this.#byOwner.get(owner)?.size === 0) this.#byOwner.delete(owner);
    return removed;
  }

  changeOne(owner, resource, data) {
    if (!Array.isArray(data) || data.length === 0) {
      if (this.#delete(resource, owner)) this.#changed.fire([resource]);
      return;
    }
    this.#set(resource, owner, data.map((d) => toMarker(owner, resource, d)).filter(Boolean));
    this.#changed.fire([resource]);
  }

  removeAll(owner) {
    const changes = [];
    for (const markers of [...(this.#byOwner.get(owner)?.values() ?? [])]) {
      if (!markers.length) continue;
      changes.push(markers[0].resource);
      this.#delete(markers[0].resource, owner);
    }
    if (changes.length) this.#changed.fire(changes);
  }

  read(filter = {}) {
    const { owner, resource, severities } = filter;
    const take = filter.take > 0 ? filter.take : Infinity;
    let lists;
    if (owner && resource) lists = [this.#byResource.get(resource.toString())?.get(owner) ?? []];
    else if (!owner && !resource) lists = [...this.#byOwner.values()].flatMap((markers) => [...markers.values()]);
    else if (URI.isUri(resource)) lists = [...(this.#byResource.get(resource.toString())?.values() ?? [])];
    else lists = [...(this.#byOwner.get(resource ?? owner)?.values() ?? [])];
    const accepted = lists.flat()
      .filter((marker) => severities === undefined || (severities & marker.severity) === marker.severity);
    return accepted.slice(0, take);
  }
}

const has = (marker, tag) => !!marker.tags && marker.tags.indexOf(tag) >= 0;

function decorationRange(model, marker) {
  let range = Range.lift(marker);
  if (marker.severity === MarkerSeverity.Hint && !has(marker, MarkerTag.Unnecessary) && !has(marker, MarkerTag.Deprecated)) {
    // A hint has room for three dots on one line.
    range = range.setEndPosition(range.startLineNumber, range.startColumn + 2);
  }
  range = model.validateRange(range);
  if (range.isEmpty()) {
    const maxColumn = model.getLineLastNonWhitespaceColumn(range.startLineNumber)
      || model.getLineMaxColumn(range.startLineNumber);
    if (maxColumn === 1 || range.endColumn >= maxColumn) return range;
    const word = model.getWordAtPosition(range.getStartPosition());
    if (word) range = new Range(range.startLineNumber, word.startColumn, range.endLineNumber, word.endColumn);
  } else if (
    marker.endColumn === Number.MAX_VALUE && marker.startColumn === 1 && range.startLineNumber === range.endLineNumber
  ) {
    const minColumn = model.getLineFirstNonWhitespaceColumn(marker.startLineNumber);
    if (minColumn < range.endColumn) {
      range = new Range(range.startLineNumber, minColumn, range.endLineNumber, range.endColumn);
      marker.startColumn = minColumn;
    }
  }
  return range;
}

const LOOKS = {
  [MarkerSeverity.Info]: ['squiggly-info', 'editorOverviewRuler.infoForeground', 'minimap.infoHighlight', 10],
  [MarkerSeverity.Warning]: ['squiggly-warning', 'editorOverviewRuler.warningForeground', 'minimap.warningHighlight', 20],
  [MarkerSeverity.Error]: ['squiggly-error', 'editorOverviewRuler.errorForeground', 'minimap.errorHighlight', 30],
};

function decorationOptions(marker) {
  let className;
  let color;
  let minimap;
  let zIndex = 0;
  if (marker.severity === MarkerSeverity.Hint) {
    if (has(marker, MarkerTag.Deprecated)) className = undefined;
    else className = has(marker, MarkerTag.Unnecessary) ? 'squiggly-unnecessary' : 'squiggly-hint';
  } else {
    const [name, ruler, inMinimap, z] = LOOKS[marker.severity] ?? LOOKS[MarkerSeverity.Error];
    className = name;
    color = { id: ruler };
    minimap = { color: { id: inMinimap }, position: MinimapPosition.Inline };
    zIndex = z;
  }
  let inlineClassName;
  if (has(marker, MarkerTag.Unnecessary)) inlineClassName = 'squiggly-inline-unnecessary';
  if (has(marker, MarkerTag.Deprecated)) inlineClassName = 'squiggly-inline-deprecated';
  return {
    description: 'marker-decoration',
    stickiness: 1,
    className,
    showIfCollapsed: true,
    overviewRuler: { color, position: OverviewRulerLane.Right },
    minimap,
    zIndex,
    inlineClassName,
  };
}

const MAX_MARKER_DECORATIONS = 5000;

/** The decorations of the markers of each model. */
export class MarkerDecorations {
  #markers;
  // For each model by its URI, the decoration of each marker. A marker that stays keeps its object.
  #models = new Map();

  constructor(markers, models) {
    this.#markers = markers;
    for (const model of models.getModels()) this.#added(model);
    models.onModelAdded((model) => this.#added(model));
    models.onModelRemoved((model) => this.#removed(model));
    markers.onMarkerChanged((resources) => {
      for (const resource of resources) {
        const entry = this.#models.get(resource.toString());
        if (entry) this.#update(entry);
      }
    });
  }

  #added(model) {
    const entry = { model, ids: new Map() };
    this.#models.set(model.uri.toString(), entry);
    this.#update(entry);
  }

  /** The marker a decoration shows (`getMarker` of the service). */
  getMarker(model, decorationId) {
    const entry = this.#models.get(model.uri.toString());
    if (!entry) return null;
    for (const [marker, id] of entry.ids) {
      if (id === decorationId) return marker;
    }
    return null;
  }

  #removed(model) {
    const { uri } = model;
    const entry = this.#models.get(uri.toString());
    if (entry) {
      model.deltaDecorations([...entry.ids.values()], []);
      this.#models.delete(uri.toString());
    }
    // The markers of a model that only lives in memory go with it.
    if (uri.scheme === 'inmemory' || uri.scheme === 'private' || uri.scheme === 'vscode') {
      for (const { owner } of this.#markers.read({ resource: uri })) this.#markers.changeOne(owner, uri, []);
    }
  }

  #update({ model, ids }) {
    const markers = new Set(this.#markers.read({ resource: model.uri, take: MAX_MARKER_DECORATIONS }));
    const removed = [...ids.keys()].filter((marker) => !markers.has(marker));
    const added = [...markers].filter((marker) => !ids.has(marker));
    if (!removed.length && !added.length) return;
    const decorations = added.map((marker) => ({
      range: decorationRange(model, marker),
      options: decorationOptions(marker),
    }));
    const newIds = model.deltaDecorations(removed.map((marker) => ids.get(marker)), decorations);
    for (const marker of removed) ids.delete(marker);
    newIds.forEach((id, i) => ids.set(added[i], id));
  }
}
