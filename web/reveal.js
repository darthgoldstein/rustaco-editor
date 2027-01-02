// How far the view scrolls to show a cursor or a range (`_computeScrollTopToRevealRange` of Monaco's `viewLines.js`).

/** `VerticalRevealType`. */
export const RevealType = {
  Simple: 0, Center: 1, CenterIfOutsideViewport: 2, Top: 3, Bottom: 4, NearTop: 5, NearTopIfOutsideViewport: 6,
};

const isOn = (value, byDefault) => (value === undefined ? byDefault : value !== 'false' && !!value);

function clampedInt(value, byDefault, min, max) {
  const n = parseInt(value, 10);
  return Number.isNaN(n) ? byDefault : Math.max(min, Math.min(max, n));
}

/** The lines above and below a cursor that stay in view with it. */
function surroundingLines(options) {
  const sticky = options.stickyScroll ?? {};
  const stickyLines = isOn(sticky.enabled, true) ? clampedInt(sticky.maxLineCount, 5, 1, 20) : 0;
  return Math.max(clampedInt(options.cursorSurroundingLines, 0, 0, 2 ** 30), stickyLines);
}

/** `ViewLayout._getContentHeight` without the lines: the last line can be scrolled up to the top. */
export function heightBeyondLastLine(options, viewportHeight) {
  return isOn(options.scrollBeyondLastLine, true) ? Math.max(0, viewportHeight - options.lineHeight) : 0;
}

/**
 * The new scroll position, or -1 to stay. `ranges` are the ranges to show: one, or the selections of several cursors.
 *
 * @param {{ top: number, height: number }} viewport
 * @param {{ ranges: object[], type?: number, source?: string, minimal?: boolean }} request
 */
export function scrollTopToReveal(viewport, options, { ranges, type = RevealType.Simple, source = 'api', minimal = false }) {
  const { lineHeight } = options;
  const viewportEnd = viewport.top + viewport.height;
  // With view zones, a line's top is not `(line - 1) * lineHeight`;
  // the shell passes the layout's `lineTop` for view lines.
  const lineTop = options.lineTop
    ?? ((line) => (line - 1) * lineHeight);
  let start = lineTop(Math.min(...ranges.map((r) => r.startLineNumber)));
  let end = lineTop(Math.max(...ranges.map((r) => r.endLineNumber))) + lineHeight;

  let above = 0;
  let below = 0;
  if ((source === 'mouse' || minimal) && options.cursorSurroundingLinesStyle !== 'all') {
    if (!minimal) above = lineHeight;
  } else {
    const context = Math.min(viewport.height / lineHeight / 2, surroundingLines(options));
    above = context * lineHeight;
    below = Math.max(0, context - 1) * lineHeight;
  }
  // One line more, which the scroll bar could cover.
  if (!minimal && (type === RevealType.Simple || type === RevealType.Bottom)) below += lineHeight;
  start -= above;
  end += below;

  const isVisible = viewport.top <= start && end <= viewportEnd;
  if (end - start > viewport.height) return ranges.length > 1 ? -1 : start;
  switch (type) {
    case RevealType.NearTop:
    case RevealType.NearTopIfOutsideViewport:
      if (type === RevealType.NearTopIfOutsideViewport && isVisible) return viewport.top;
      return Math.max(end - viewport.height, start - Math.max(5 * lineHeight, viewport.height * 0.2));
    case RevealType.Center:
    case RevealType.CenterIfOutsideViewport:
      if (type === RevealType.CenterIfOutsideViewport && isVisible) return viewport.top;
      // Monaco's scroll positions are whole numbers.
      return Math.max(0, (start + end) / 2 - viewport.height / 2) | 0;
    default:
      return minimumScrolling(viewport.top | 0, viewportEnd | 0, start | 0, end | 0, type);
  }
}

/** `_computeMinimumScrolling`. */
function minimumScrolling(viewportStart, viewportEnd, start, end, type) {
  const length = viewportEnd - viewportStart;
  if (end - start >= length || type === RevealType.Top) return start;
  if (type === RevealType.Bottom) return Math.max(0, end - length);
  if (start < viewportStart) return start;
  return end > viewportEnd ? Math.max(0, end - length) : viewportStart;
}
