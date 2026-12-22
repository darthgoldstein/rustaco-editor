// Cancellation tokens (`cancellation.js` of monaco-editor 0.58.0).

import { Emitter } from './events.js';

const None = Object.freeze({
  isCancellationRequested: false,
  onCancellationRequested: () => ({ dispose() {} }),
});

const soon = Object.freeze((callback, context) => {
  const handle = setTimeout(callback.bind(context), 0);
  return { dispose() { clearTimeout(handle); } };
});

const Cancelled = Object.freeze({ isCancellationRequested: true, onCancellationRequested: soon });

class MutableToken {
  #isCancelled = false;
  #emitter = null;

  cancel() {
    if (this.#isCancelled) return;
    this.#isCancelled = true;
    if (this.#emitter) {
      this.#emitter.fire(undefined);
      this.dispose();
    }
  }

  get isCancellationRequested() {
    return this.#isCancelled;
  }

  get onCancellationRequested() {
    if (this.#isCancelled) return soon;
    this.#emitter ??= new Emitter();
    return this.#emitter.event;
  }

  dispose() {
    this.#emitter?.dispose();
    this.#emitter = null;
  }
}

export class CancellationTokenSource {
  #token = undefined;
  #parentListener = undefined;

  constructor(parent) {
    this.#parentListener = parent && parent.onCancellationRequested(this.cancel, this);
  }

  get token() {
    this.#token ??= new MutableToken();
    return this.#token;
  }

  cancel() {
    if (!this.#token) this.#token = Cancelled;
    else if (this.#token instanceof MutableToken) this.#token.cancel();
  }

  dispose(cancel = false) {
    if (cancel) this.cancel();
    this.#parentListener?.dispose();
    if (!this.#token) this.#token = None;
    else if (this.#token instanceof MutableToken) this.#token.dispose();
  }
}
