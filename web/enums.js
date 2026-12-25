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

// Suggest enums (values from Monaco 0.58.0 editor.api.d.ts).
export const CompletionItemKind = numbered({
  Method: 0, Function: 1, Constructor: 2, Field: 3, Variable: 4, Class: 5, Struct: 6, Interface: 7,
  Module: 8, Property: 9, Event: 10, Operator: 11, Unit: 12, Value: 13, Constant: 14, Enum: 15,
  EnumMember: 16, Keyword: 17, Text: 18, Color: 19, File: 20, Reference: 21, Customcolor: 22,
  Folder: 23, TypeParameter: 24, User: 25, Issue: 26, Tool: 27, Snippet: 28,
});
export const CompletionItemTag = numbered({ Deprecated: 1 });
export const CompletionItemInsertTextRule = numbered({ None: 0, KeepWhitespace: 1, InsertAsSnippet: 4 });
export const CompletionTriggerKind = numbered({ Invoke: 0, TriggerCharacter: 1, TriggerForIncompleteCompletions: 2 });
export const IndentAction = numbered({ None: 0, Indent: 1, IndentOutdent: 2, Outdent: 3 });

// Code action enums (values from Monaco 0.58.0 editor.api.d.ts).
export const CodeActionTriggerType = numbered({ Invoke: 1, Auto: 2 });

// Rename / linked editing / word highlight enums (values from Monaco 0.58.0 editor.api.d.ts).
export const DocumentHighlightKind = numbered({ Text: 0, Read: 1, Write: 2 });
export const NewSymbolNameTag = numbered({ AIGenerated: 1 });
export const NewSymbolNameTriggerKind = numbered({ Invoke: 0, Automatic: 1 });

// Go to definition / references / document symbols enums (values from
// Monaco 0.58.0 editor.api.d.ts).
export const SymbolKind = numbered({
  File: 0, Module: 1, Namespace: 2, Package: 3, Class: 4, Method: 5,
  Property: 6, Field: 7, Constructor: 8, Enum: 9, Interface: 10,
  Function: 11, Variable: 12, Constant: 13, String: 14, Number: 15,
  Boolean: 16, Array: 17, Object: 18, Key: 19, Null: 20, EnumMember: 21,
  Struct: 22, Event: 23, Operator: 24, TypeParameter: 25,
});
export const SymbolTag = numbered({ Deprecated: 1 });

// Parameter hints / inlay hints enums (values from Monaco 0.58.0
// editor.api.d.ts).
export const SignatureHelpTriggerKind = numbered({ Invoke: 1, TriggerCharacter: 2, ContentChange: 3 });
export const InlayHintKind = numbered({ Type: 1, Parameter: 2 });

// Inline completions enums (values from Monaco 0.58.0 editor.api.d.ts).
export const InlineCompletionTriggerKind = numbered({ Automatic: 0, Explicit: 1 });
export const InlineCompletionHintStyle = numbered({ Code: 1, Label: 2 });
export const InlineCompletionEndOfLifeReasonKind = numbered({ Accepted: 0, Rejected: 1, Ignored: 2 });
export const PartialAcceptTriggerKind = numbered({ Word: 0, Line: 1, Suggest: 2 });
