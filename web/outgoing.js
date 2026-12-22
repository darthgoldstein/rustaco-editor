// The events that an editor sends out (`viewModelEventDispatcher.js` of monaco-editor 0.58.0).
//
// While the editor is doing something, its events wait. Two changes of the cursors that wait become one, and one that
// ends where it started is dropped.

import { onUnexpectedError } from './events.js';

const sameSelections = (a, b) => (
  a === b || (!!a && !!b && a.length === b.length && a.every((selection, i) => selection.equalsSelection(b[i])))
);

/** An event of one kind, which the editor fires with `fire()`. */
export class OutgoingEvent {
  constructor(fire) {
    this.fire = fire;
  }

  isNoOp() {
    return false;
  }

  merge() {
    return null;
  }
}

export class CursorEvent extends OutgoingEvent {
  /** `change` has the selections and the version of the model before and after, the source and the reason. */
  constructor(change, fire) {
    super(() => fire(change));
    this.change = change;
    this.send = fire;
  }

  isNoOp() {
    const { oldSelections, selections, oldModelVersionId, modelVersionId } = this.change;
    return oldModelVersionId === modelVersionId && sameSelections(oldSelections, selections);
  }

  merge(other) {
    if (!(other instanceof CursorEvent)) return null;
    const { oldSelections, oldModelVersionId } = this.change;
    return new CursorEvent({ ...other.change, oldSelections, oldModelVersionId }, other.send);
  }
}

export class OutgoingEvents {
  #waiting = [];
  // What the open operation has collected, or null without one.
  #collected = null;
  #depth = 0;

  /** Sends an event, after those that wait. */
  emit(event) {
    this.#add(event);
    this.#send();
  }

  /** Runs an operation. The events that `collect` gets go out at its end. */
  collect(run) {
    if (this.#depth++ === 0) this.#collected = [];
    try {
      return run((event) => this.#collected.push(event));
    } finally {
      if (--this.#depth === 0) {
        const events = this.#collected;
        this.#collected = null;
        for (const event of events) this.#add(event);
      }
      this.#send();
    }
  }

  #add(event) {
    for (let i = 0; i < this.#waiting.length; i++) {
      const merged = this.#waiting[i].merge(event);
      if (merged) {
        this.#waiting[i] = merged;
        return;
      }
    }
    this.#waiting.push(event);
  }

  #send() {
    while (this.#waiting.length && !this.#collected) {
      const event = this.#waiting.shift();
      if (event.isNoOp()) continue;
      try {
        event.fire();
      } catch (e) {
        onUnexpectedError(e);
      }
    }
  }
}
