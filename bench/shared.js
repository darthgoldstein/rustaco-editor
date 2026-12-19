// Shared helpers for the benchmark pages. Both editors load this same file,
// so fixtures, frame timing and key timing are identical for both.
(function () {
  // Deterministic PRNG so every run and every editor gets the same document.
  function rng(seed) {
    let s = seed >>> 0;
    return () => (s = (s * 1664525 + 1013904223) >>> 0) / 4294967296;
  }

  const WORDS = [
    'let', 'fn', 'value', 'index', 'result', 'buffer', 'mut', 'return', 'struct',
    'impl', 'trait', 'Option', 'Vec', 'string', 'self', 'match', 'if', 'else',
  ];

  /** `lines` lines of varied length, with occasional indentation and non-ASCII text. */
  function makeFixture(lines, seed = 42) {
    const r = rng(seed);
    const out = new Array(lines);
    for (let i = 0; i < lines; i++) {
      const n = 3 + Math.floor(r() * 14);
      const parts = new Array(n);
      for (let j = 0; j < n; j++) parts[j] = WORDS[Math.floor(r() * WORDS.length)];
      const indent = r() < 0.02 ? '    ' : '';
      const tail = r() < 0.02 ? ' // café 世界' : '';
      out[i] = indent + parts.join(' ') + tail;
    }
    return out.join('\n');
  }

  // Animation frame timestamps, recorded continuously so any window can be analysed.
  window.__frames = [];
  (function loop() {
    window.__frames.push(performance.now());
    requestAnimationFrame(loop);
  })();

  // Timestamp of the most recent keydown, from the browser's input pipeline.
  window.__lastKeydown = 0;
  document.addEventListener(
    'keydown',
    (e) => {
      window.__lastKeydown = e.timeStamp;
    },
    true,
  );

  /**
   * Latency from a keydown to the start of the frame after the one that rendered it.
   * Frame i+1 is the first frame starting after the keydown; its paint includes the
   * change, which is presented before frame i+2 starts.
   */
  function keyLatency(ts) {
    return new Promise((resolve) => {
      const check = () => {
        const f = window.__frames;
        let i = f.length - 1;
        while (i >= 0 && f[i] >= ts) i--;
        if (i + 2 < f.length) resolve(f[i + 2] - ts);
        else requestAnimationFrame(check);
      };
      check();
    });
  }

  // Synchronous handler time per key event. The window capture listener runs before
  // the editor's handlers and the window bubble listener runs after them, so the gap is
  // the time the editor spent handling the event. If an editor stops propagation,
  // `completed` will lag `started`, and the runner reports it.
  window.__work = { pending: {}, total: 0, started: 0, completed: 0 };
  for (const type of ['keydown', 'input']) {
    window.addEventListener(
      type,
      () => {
        window.__work.pending[type] = performance.now();
        window.__work.started++;
      },
      true,
    );
    window.addEventListener(
      type,
      () => {
        const s = window.__work.pending[type];
        if (s === undefined) return;
        window.__work.total += performance.now() - s;
        window.__work.completed++;
        delete window.__work.pending[type];
      },
      false,
    );
  }

  function nextFrames(n) {
    return new Promise((resolve) => {
      let left = n;
      const step = () => (--left <= 0 ? resolve() : requestAnimationFrame(step));
      requestAnimationFrame(step);
    });
  }

  function webglRenderer() {
    const c = document.createElement('canvas');
    const gl = c.getContext('webgl');
    const ext = gl && gl.getExtension('WEBGL_debug_renderer_info');
    return ext ? gl.getParameter(ext.UNMASKED_RENDERER_WEBGL) : 'unavailable';
  }

  window.bench = { makeFixture, keyLatency, nextFrames, webglRenderer };
  window.benchWorkReset = () => {
    window.__work.total = 0;
    window.__work.started = 0;
    window.__work.completed = 0;
  };
  window.benchWorkRead = () => ({ ...window.__work, pending: undefined });
})();
