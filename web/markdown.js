// Pinned markdown rendering (milestone 8): Monaco's own
// `base/browser/markdownRenderer.js` over the pinned marked and DOMPurify
// builds, vendored byte-for-byte under web/pinned/vs/ by
// scripts/vendor-pinned.cjs. The module graph is loaded lazily and awaited
// by `ready()`, so widget syncs can render synchronously afterwards.

let pinned = null;
let loading = null;

export function ensureMarkdown() {
  loading ??= import('./pinned/vs/base/browser/markdownRenderer.js')
    .then((module) => { pinned = module; return module; });
  return loading;
}

export function markdownLoaded() {
  return pinned !== null;
}

/**
 * Renders one markdown string with the pinned renderer. Returns
 * `{ html, hasCode }`, or null before `ensureMarkdown()` resolves.
 * `codeBlockRendererSync(lang, text)` may return an element for a code
 * block (Monaco's editor code-block renderer shape: a span wrapping
 * `.monaco-tokenized-source`); without it code blocks render as the
 * placeholder text, as Monaco's async renderer first paints them.
 */
export function renderMarkdownHtml(markdown, codeBlockRendererSync, allowedOrigins = []) {
  if (!pinned) return null;
  const rendered = pinned.renderMarkdown(markdown, {
    codeBlockRendererSync,
    // Monaco standalone defaults `markdownImages.allowedOrigins` to []
    // (remote images stripped); `true` allows every origin.
    sanitizerConfig: allowedOrigins === true ? undefined : {
      remoteImageIsAllowed: (uri) => {
        try {
          const origin = new URL(uri.toString()).origin;
          return origin !== 'null' && allowedOrigins.includes(origin);
        } catch {
          return false;
        }
      },
    },
    // Links keep their href (portable targets) and data-href; the Rust
    // widget intercepts clicks and reports them to the shell, which owns
    // opener/command routing. The handler here only makes the pinned
    // renderer treat links as handled.
    actionHandler: () => {},
  });
  const element = rendered.element;
  const hasCode = element.querySelector('div.code') !== null;
  const html = element.innerHTML;
  rendered.dispose();
  return { html, hasCode };
}

/** Monaco's `renderAsPlaintext` over the pinned renderer, or null. */
export function renderMarkdownPlainText(markdown) {
  if (!pinned) return null;
  return pinned.renderAsPlaintext(markdown);
}
