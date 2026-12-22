// The enums of `monaco` and `monaco.editor` that models and their events use, with Monaco's values. As in Monaco, an enum
// also maps each value to its name.

function numbered(names) {
  const out = {};
  for (const [name, value] of Object.entries(names)) {
    out[name] = value;
    out[value] = name;
  }
  return out;
}

export const SelectionDirection = numbered({ LTR: 0, RTL: 1 });
export const MarkerSeverity = numbered({ Hint: 1, Info: 2, Warning: 4, Error: 8 });
export const MarkerTag = numbered({ Unnecessary: 1, Deprecated: 2 });

export const CursorChangeReason = numbered({
  NotSet: 0, ContentFlush: 1, RecoverFromMarkers: 2, Explicit: 3, Paste: 4, Undo: 5, Redo: 6,
});
export const DefaultEndOfLine = numbered({ LF: 1, CRLF: 2 });
export const EndOfLinePreference = numbered({ TextDefined: 0, LF: 1, CRLF: 2 });
export const EndOfLineSequence = numbered({ LF: 0, CRLF: 1 });
export const GlyphMarginLane = numbered({ Left: 1, Center: 2, Right: 3 });
export const InjectedTextCursorStops = numbered({ Both: 0, Right: 1, Left: 2, None: 3 });
export const MinimapPosition = numbered({ Inline: 1, Gutter: 2 });
export const MinimapSectionHeaderStyle = numbered({ Normal: 1, Underlined: 2 });
export const OverviewRulerLane = numbered({ Left: 1, Center: 2, Right: 4, Full: 7 });
export const PositionAffinity = numbered({
  Left: 0, Right: 1, None: 2, LeftOfInjectedText: 3, RightOfInjectedText: 4,
});
export const TextDirection = numbered({ LTR: 0, RTL: 1 });
export const TrackedRangeStickiness = numbered({
  AlwaysGrowsWhenTypingAtEdges: 0, NeverGrowsWhenTypingAtEdges: 1, GrowsOnlyWhenTypingBefore: 2,
  GrowsOnlyWhenTypingAfter: 3,
});
