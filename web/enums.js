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

// Milestone 6 enums (values from Monaco 0.58.0 editor.api.d.ts).
export const ScrollbarVisibility = numbered({ Auto: 1, Hidden: 2, Visible: 3 });
export const AccessibilitySupport = numbered({ Unknown: 0, Disabled: 1, Enabled: 2 });
export const TextEditorCursorBlinkingStyle = numbered({ Hidden: 0, Blink: 1, Smooth: 2, Phase: 3, Expand: 4, Solid: 5 });
export const TextEditorCursorStyle = numbered({ Line: 1, Block: 2, Underline: 3, LineThin: 4, BlockOutline: 5, UnderlineThin: 6 });
export const RenderMinimap = numbered({ None: 0, Text: 1, Blocks: 2 });
export const ShowLightbulbIconMode = { Off: 'off', OnCode: 'onCode', On: 'on' };
export const RenderLineNumbersType = numbered({ Off: 0, On: 1, Relative: 2, Interval: 3, Custom: 4 });
export const WrappingIndent = numbered({ None: 0, Same: 1, Indent: 2, DeepIndent: 3 });
export const ScrollType = numbered({ Smooth: 0, Immediate: 1 });
export const MouseTargetType = numbered({
  UNKNOWN: 0, TEXTAREA: 1, GUTTER_GLYPH_MARGIN: 2, GUTTER_LINE_NUMBERS: 3,
  GUTTER_LINE_DECORATIONS: 4, GUTTER_VIEW_ZONE: 5, CONTENT_TEXT: 6, CONTENT_EMPTY: 7,
  CONTENT_VIEW_ZONE: 8, CONTENT_WIDGET: 9, OVERVIEW_RULER: 10, SCROLLBAR: 11,
  OVERLAY_WIDGET: 12, OUTSIDE_EDITOR: 13,
});
export const ContentWidgetPositionPreference = numbered({ EXACT: 0, ABOVE: 1, BELOW: 2 });
export const OverlayWidgetPositionPreference = numbered({ TOP_RIGHT_CORNER: 0, BOTTOM_RIGHT_CORNER: 1, TOP_CENTER: 2 });
export const EditorAutoIndentStrategy = numbered({ None: 0, Keep: 1, Brackets: 2, Advanced: 3, Full: 4 });
