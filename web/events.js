// Monaco's event emitters (`event.js` of monaco-editor 0.58.0), without its leak warnings and profiling.
//
// The order of delivery is Monaco's. A listener that fires an emitter first finishes the delivery that is going on, for
// all emitters that share the queue, and a listener that throws does not keep the others from being called.

const NO_LISTENER = Object.freeze({ dispose() {} });

/** Monaco's `onUnexpectedError`: the error surfaces on its own, and does not disturb the caller. */
export function onUnexpectedError(e) {
  setTimeout(() => {
    if (e.stack) throw new Error(`${e.message}\n\n${e.stack}`);
    throw e;
  }, 0);
}

export function toDisposable(dispose) {
  let disposed = false;
  return {
    dispose() {
      if (disposed) return;
      disposed = true;
      dispose();
    },
  };
}

/** The delivery that is going on. Emitters that share one deliver their events one after the other. */
export class DeliveryQueue {
  i = -1;
  end = 0;
  current = undefined;
  value = undefined;

  enqueue(emitter, value, end) {
    this.i = 0;
    this.end = end;
    this.current = emitter;
    this.value = value;
  }

  reset() {
    this.i = this.end;
    this.current = undefined;
    this.value = undefined;
  }
}

class Listener {
  constructor(call) {
    this.call = call;
  }
}

export class Emitter {
  #size = 0;
  // One `Listener`, or a list of them with holes where some were removed.
  #listeners = undefined;
  #queue;
  #disposed = false;
  #event = undefined;

  constructor(options) {
    this.#queue = options?.deliveryQueue;
  }

  dispose() {
    if (this.#disposed) return;
    this.#disposed = true;
    if (this.#queue?.current === this) this.#queue.reset();
    this.#listeners = undefined;
    this.#size = 0;
  }

  /** The function that adds a listener: `event(listener, thisArgs, disposables)`. */
  get event() {
    this.#event ??= (callback, thisArgs, disposables) => {
      if (this.#disposed) return NO_LISTENER;
      const listener = new Listener(thisArgs ? callback.bind(thisArgs) : callback);
      if (!this.#listeners) {
        this.#listeners = listener;
      } else if (this.#listeners instanceof Listener) {
        this.#queue ??= new DeliveryQueue();
        this.#listeners = [this.#listeners, listener];
      } else {
        this.#listeners.push(listener);
      }
      this.#size++;
      const result = toDisposable(() => this.#remove(listener));
      if (Array.isArray(disposables)) disposables.push(result);
      else disposables?.add(result);
      return result;
    };
    return this.#event;
  }

  #remove(listener) {
    if (!this.#listeners) return;
    if (this.#size === 1) {
      this.#listeners = undefined;
      this.#size = 0;
      return;
    }
    const listeners = this.#listeners;
    this.#size--;
    listeners[listeners.indexOf(listener)] = undefined;
    if (this.#size * 2 > listeners.length) return;
    const queue = this.#queue.current === this ? this.#queue : null;
    let n = 0;
    for (let i = 0; i < listeners.length; i++) {
      if (listeners[i]) {
        listeners[n++] = listeners[i];
      } else if (queue && n < queue.end) {
        queue.end--;
        if (n < queue.i) queue.i--;
      }
    }
    listeners.length = n;
  }

  static #deliver(listener, value) {
    if (!listener) return;
    try {
      listener.call(value);
    } catch (e) {
      onUnexpectedError(e);
    }
  }

  static #deliverQueue(queue) {
    const listeners = queue.current.#listeners;
    while (queue.i < queue.end) {
      // The index moves on first, because the listener may come back here.
      Emitter.#deliver(listeners[queue.i++], queue.value);
    }
    queue.reset();
  }

  fire(event) {
    if (this.#queue?.current) Emitter.#deliverQueue(this.#queue);
    if (this.#listeners instanceof Listener) {
      Emitter.#deliver(this.#listeners, event);
    } else if (this.#listeners) {
      this.#queue.enqueue(this, event, this.#listeners.length);
      Emitter.#deliverQueue(this.#queue);
    }
  }

  hasListeners() {
    return this.#size > 0;
  }
}

/** Fires once for all events of a microtask, merged into one. */
export class MicrotaskEmitter extends Emitter {
  #queued = [];
  #merge;

  constructor(merge) {
    super();
    this.#merge = merge;
  }

  fire(event) {
    if (!this.hasListeners()) return;
    this.#queued.push(event);
    if (this.#queued.length > 1) return;
    queueMicrotask(() => {
      super.fire(this.#merge(this.#queued));
      this.#queued = [];
    });
  }
}
