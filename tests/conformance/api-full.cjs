// The full-API audit cases (milestone 9): every remaining declaration
// of editor.api.d.ts exercised against Monaco's oracle — namespace
// completeness, FontInfo/BareFontInfo/EditorZoom, computed options,
// layout info, keyboard/mouse/scroll event payloads, mouse targets,
// ICommand execution, widgets, markers, decorations, diff line
// changes and the shape-only interfaces whose values the editor
// accepts, honours or produces. Runs in the conformance page on both
// sides; the runner compares the two results key by key.

async function describeFull() {
  const { api } = window;
  const out = {};
  const keys = (o) => (o ? Object.keys(o).sort() : null);
  const publicKeys = (o) => keys(o)?.filter((k) => !k.startsWith('_'));
  const shape = (v) => {
    if (v === undefined) return '<undefined>';
    if (v === null || typeof v !== 'object') return v;
    if (Array.isArray(v)) return v.map(shape);
    return { keys: keys(v) };
  };
  const record = (name, run) => {
    try {
      out[name] = run();
    } catch (e) {
      out[name] = `throws ${e?.message ?? e}`;
    }
  };
  const recordAsync = async (name, run) => {
    try {
      out[name] = await run();
    } catch (e) {
      out[name] = `throws ${e?.message ?? e}`;
    }
  };

  // -- Namespace completeness -------------------------------------------
  // `lsp` is Monaco's AMD-only extra, not an editor.api.d.ts export.
  out.topKeys = keys(api).filter((k) => k !== 'lsp');
  out.editorKeys = keys(api.editor);
  out.languagesKeys = keys(api.languages);
  out.workerNamespace = 'worker' in api ? typeof api.worker : '<absent>';
  out.editorArities = Object.fromEntries(Object.entries(api.editor)
    .filter(([, v]) => typeof v === 'function')
    .map(([k, v]) => [k, v.length]));
  out.languagesArities = Object.fromEntries(Object.entries(api.languages)
    .filter(([, v]) => typeof v === 'function')
    .map(([k, v]) => [k, v.length]));
  out.globalMonaco = typeof window.monaco;

  // -- FontInfo / BareFontInfo / EditorZoom / remeasureFonts -------------
  record('fontInfoClass', () => {
    const fi = new api.editor.FontInfo({
      pixelRatio: 1, fontFamily: 'Foo Bar', fontWeight: 'normal',
      fontSize: 14, fontFeatureSettings: '', fontVariationSettings: '',
      lineHeight: 19, letterSpacing: 0, isMonospace: true,
      typicalHalfwidthCharacterWidth: 8, typicalFullwidthCharacterWidth: 16,
      canUseHalfwidthRightwardsArrow: false, spaceWidth: 8, middotWidth: 8,
      wsmiddotWidth: 8, maxDigitWidth: 8,
    }, true);
    return {
      keys: keys(fi), massaged: fi.getMassagedFontFamily(),
      id: fi.getId(), equalsSelf: fi.equals(fi),
      instanceBare: fi instanceof api.editor.BareFontInfo, version: fi.version,
    };
  });
  record('bareFontInfoClass', () => {
    const b = new api.editor.BareFontInfo({
      pixelRatio: 2, fontFamily: 'Foo', fontWeight: 'bold', fontSize: 12,
      fontFeatureSettings: '', fontVariationSettings: '', lineHeight: 18.7,
      letterSpacing: 1,
    });
    return {
      keys: keys(b), lineHeight: b.lineHeight,
      massaged: b.getMassagedFontFamily(), id: b.getId(),
    };
  });
  record('editorZoom', () => {
    const seen = [];
    const d = api.editor.EditorZoom.onDidChangeZoomLevel((v) => seen.push(v));
    api.editor.EditorZoom.setZoomLevel(2);
    const level = api.editor.EditorZoom.getZoomLevel();
    api.editor.EditorZoom.setZoomLevel(99);
    const clamped = api.editor.EditorZoom.getZoomLevel();
    api.editor.EditorZoom.setZoomLevel(0);
    d.dispose();
    api.editor.EditorZoom.setZoomLevel(1);
    api.editor.EditorZoom.setZoomLevel(0);
    return { seen, level, clamped, keys: keys(api.editor.EditorZoom)
      .filter((k) => !k.startsWith('_')) };
  });
  record('remeasureFonts', () => ({
    type: typeof api.editor.remeasureFonts,
    length: api.editor.remeasureFonts.length,
    returns: String(api.editor.remeasureFonts()),
  }));

  // -- EditorOptions registry --------------------------------------------
  record('editorOptionsRegistry', () => {
    const eo = api.editor.EditorOptions;
    const fontSize = eo.fontSize;
    return {
      count: keys(eo).length,
      fontSizeKeys: keys(fontSize),
      fontSize: [fontSize.id, fontSize.name, fontSize.defaultValue],
      applySame: shape(fontSize.applyUpdate(14, 14)),
      applyChange: fontSize.applyUpdate(14, 16),
      applyObject: eo.minimap.applyUpdate(
        { enabled: true }, { enabled: false }).didChange,
      guidesName: eo.bracketPairGuides?.name,
    };
  });

  // -- An editor over a 100-line document --------------------------------
  const host = document.createElement('div');
  host.style.cssText = 'width:600px;height:300px';
  document.body.append(host);
  const value = Array.from(
    { length: 100 }, (_, i) => `line ${i + 1} hello world`).join('\n');
  const ed = api.editor.create(host, {
    value, language: 'javascript', fontSize: 14,
  });
  await new Promise((resolve) => setTimeout(resolve, 100));
  const model = ed.getModel();

  record('rawOptions', () => {
    const raw = ed.getRawOptions();
    const { value: _value, ...rest } = raw;
    return { keys: keys(raw).filter((k) => k !== 'inlineCompletionsAccessibilityVerbose'), rest };
  });
  record('computedOptions', () => {
    const opts = ed.getOptions();
    const computed = {};
    for (const [name, id] of Object.entries(api.editor.EditorOption)) {
      if (typeof id !== 'number') continue;
      const v = opts.get(id);
      computed[name] = v && typeof v === 'object' ? { keys: keys(v) } : shape(v);
    }
    return { optsKeys: keys(opts), valuesLength: opts._values.length, computed };
  });
  record('getOptionById', () => ({
    fontSize: ed.getOption(api.editor.EditorOption.fontSize),
    lineHeight: ed.getOption(api.editor.EditorOption.lineHeight),
    fontFamily: ed.getOption(api.editor.EditorOption.fontFamily),
    wrappingInfo: ed.getOption(api.editor.EditorOption.wrappingInfo),
    fontInfoKeys: keys(ed.getOption(api.editor.EditorOption.fontInfo)),
    layoutInfoKeys: keys(ed.getOption(api.editor.EditorOption.layoutInfo)),
  }));
  record('layoutInfo', () => {
    const layout = ed.getLayoutInfo();
    return {
      keys: keys(layout),
      minimapKeys: keys(layout.minimap),
      overviewRulerKeys: keys(layout.overviewRuler),
      renderMinimap: layout.minimap.renderMinimap,
      wrappingColumn: layout.wrappingColumn,
      isViewportWrapping: layout.isViewportWrapping,
      isWordWrapMinified: layout.isWordWrapMinified,
      viewportColumnType: typeof layout.viewportColumn,
      width: layout.width, height: layout.height,
      contentLeft: layout.contentLeft,
      lineNumbersWidth: layout.lineNumbersWidth,
    };
  });
  record('applyFontInfo', () => {
    const target = document.createElement('div');
    ed.applyFontInfo(target);
    return target.getAttribute('style');
  });
  record('editorMethods', () => {
    const names = [
      'onKeyDown', 'onKeyUp', 'onMouseLeave', 'onDidLayoutChange',
      'onBeginUpdate', 'onEndUpdate', 'hasPendingScrollAnimation',
      'executeCommand', 'executeCommands', 'revealAllCursors',
      'getFontSizeAtPosition', 'getTopForPosition',
      'getLineHeightForPosition', 'getOffsetForColumn', 'getWidthOfLine',
      'renderAsync', 'setBanner', 'handleInitialized',
      'getVisibleColumnFromPosition', 'getTargetAtClientPoint',
      'applyFontInfo', 'getLayoutInfo', 'createContextKey', 'addAction',
      'addCommand', 'updateOptions', 'getContribution',
      'createDecorationsCollection', 'saveViewState', 'restoreViewState',
    ];
    return Object.fromEntries(names.map((n) => [n, typeof ed[n]]));
  });
  record('miscGetters', () => ({
    visibleColumn: ed.getVisibleColumnFromPosition(
      { lineNumber: 1, column: 8 }),
    topForPosition: ed.getTopForPosition(2, 1),
    lineHeightForPosition: ed.getLineHeightForPosition(
      { lineNumber: 1, column: 1 }),
    fontSizeAtPosition: ed.getFontSizeAtPosition(
      { lineNumber: 1, column: 1 }),
    hasPendingScrollAnimation: ed.hasPendingScrollAnimation(),
    inComposition: ed.inComposition,
    word: model.getWordAtPosition({ lineNumber: 1, column: 8 }),
  }));

  // -- Events -------------------------------------------------------------
  const events = {};
  const rec = (name) => {
    ed[name]((e) => {
      (events[name] ??= []).push(e ? keys(e) : String(e));
    });
  };
  ['onKeyDown', 'onKeyUp', 'onMouseLeave', 'onDidScrollChange',
    'onDidContentSizeChange', 'onDidLayoutChange', 'onBeginUpdate',
    'onEndUpdate', 'onDidChangeCursorPosition',
    'onDidChangeCursorSelection', 'onDidChangeModelContent',
    'onDidChangeConfiguration', 'onDidPaste'].forEach(rec);
  let keyboard = null;
  ed.onKeyDown((e) => {
    keyboard = {
      keys: keys(e), keyCode: e.keyCode, code: e.code,
      equalsKeyA: e.equals(api.KeyCode.KeyA),
      equalsCtrlA: e.equals(api.KeyMod.CtrlCmd | api.KeyCode.KeyA),
      brand: e._standardKeyboardEventBrand,
      targetTag: e.target?.tagName,
      browserEventType: e.browserEvent?.type,
    };
  });
  let mouse = null;
  ed.onMouseDown((e) => {
    mouse = {
      eventKeys: keys(e.event).filter((k) => !k.startsWith('_')),
      leftButton: e.event.leftButton,
      detail: e.event.detail,
      target: {
        keys: keys(e.target), type: e.target.type,
        mouseColumn: e.target.mouseColumn,
        position: [e.target.position.lineNumber, e.target.position.column],
        detail: e.target.detail,
      },
    };
  });
  let scroll = null;
  ed.onDidScrollChange((e) => {
    if (scroll && scroll.scrollTop === 100) return;
    scroll = {
      keys: keys(e).filter((k) => !k.startsWith('_') && k !== 'kind'),
      scrollTop: e.scrollTop, scrollTopChanged: e.scrollTopChanged,
      scrollWidthType: typeof e.scrollWidth,
      scrollHeightType: typeof e.scrollHeight,
    };
  });
  ed.focus();
  const textarea = host.querySelector('textarea');
  const keyEvent = new KeyboardEvent('keydown', {
    key: 'a', code: 'KeyA', bubbles: true, cancelable: true,
  });
  Object.defineProperty(keyEvent, 'keyCode', { value: 65 });
  textarea?.dispatchEvent(keyEvent);
  textarea?.dispatchEvent(new KeyboardEvent('keyup', {
    key: 'a', code: 'KeyA', bubbles: true,
  }));
  const rect = host.getBoundingClientRect();
  const at = (x, y) => document.elementFromPoint(rect.left + x, rect.top + y);
  at(100, 10)?.dispatchEvent(new MouseEvent('mousedown', {
    bubbles: true, clientX: rect.left + 100, clientY: rect.top + 10,
    button: 0, detail: 1,
  }));
  host.dispatchEvent(new MouseEvent('mouseleave', { bubbles: true }));
  host.querySelector('.monaco-editor')
    ?.dispatchEvent(new MouseEvent('mouseleave', { bubbles: true }));
  ed.setScrollTop(100);
  await new Promise((resolve) => setTimeout(resolve, 50));
  ed.layout({ width: 500, height: 250 });
  await new Promise((resolve) => setTimeout(resolve, 50));
  ed.setPosition({ lineNumber: 2, column: 3 });
  ed.setSelection({
    startLineNumber: 2, startColumn: 1, endLineNumber: 2, endColumn: 5,
  });
  model.applyEdits([{
    range: new api.Range(1, 1, 1, 1), text: 'X',
  }]);
  ed.updateOptions({ fontSize: 15 });
  ed.updateOptions({ fontSize: 14 });
  await new Promise((resolve) => setTimeout(resolve, 50));
  out.eventKeys = Object.fromEntries(Object.entries(events)
    .map(([name, list]) => [name, list[0]]));
  out.eventCounts = Object.fromEntries(Object.entries(events)
    .map(([name, list]) => [name, list.length > 0]));
  out.keyboardEvent = keyboard;
  out.mouseEvent = mouse;
  out.scrollEvent = scroll;

  record('mouseTargets', () => {
    const r = host.getBoundingClientRect();
    const target = (x, y) => {
      const t = ed.getTargetAtClientPoint(r.left + x, r.top + y);
      return t ? {
        keys: keys(t), type: t.type, mouseColumn: t.mouseColumn,
        detail: t.detail,
        position: t.position
          && [t.position.lineNumber, t.position.column],
        range: t.range && String(t.range),
      } : null;
    };
    return {
      content: target(100, 10), margin: target(10, 10),
      gutter: target(50, 10), empty: target(400, 10),
      below: target(100, 290), scrollbar: target(495, 100),
      outside: target(-5, -5),
    };
  });

  // -- Milestone 10 ruled declarations --------------------------------
  // The OUTSIDE_EDITOR target is produced while dragging (covered
  // with a real mouse in mouse-run.cjs); the comment-thread,
  // tree-sitter and inline-completion model/provider-option types
  // have no standalone registration or consumption surface.
  record('m10RuledDeclarations', () => {
    const provider = {
      modelInfo: { models: [{ name: 'm', id: 'm1' }], currentModelId: 'm1' },
      providerOptions: [{
        id: 'o', label: 'O',
        values: [{ id: 'v', label: 'V' }], currentValueId: 'v',
      }],
      setModelId: async () => {},
      setProviderOption: async () => {},
      provideInlineCompletions: () => ({ items: [] }),
      disposeInlineCompletions: () => {},
    };
    const registration = api.languages
      .registerInlineCompletionsProvider('plaintext', provider);
    const accepted = typeof registration.dispose;
    registration.dispose();
    return {
      commentOrTreeKeys: keys(api.languages)
        .filter((k) => /comment|tree|syntax/i.test(k)),
      editorCommentKeys: keys(api.editor)
        .filter((k) => /comment/i.test(k)),
      dragSurface: ['onMouseDrag', 'onMouseDrop', 'onMouseDropCanceled']
        .map((name) => typeof ed[name]),
      outsideEditorType: api.editor.MouseTargetType.OUTSIDE_EDITOR,
      inlineProviderAccepted: accepted,
      providerFieldsKept: [provider.modelInfo.currentModelId,
        provider.providerOptions[0].currentValueId],
    };
  });

  // -- Layout info, minimap, banner, glyph lanes, widget targets ------
  await recordAsync('layoutBannerGlyphMouse', async () => {
    const host2 = document.createElement('div');
    host2.style.cssText = 'width:1000px;height:400px';
    document.body.append(host2);
    const ed2 = api.editor.create(host2, {
      value: Array.from({ length: 100 }, (_, i) => `line ${i + 1} abcdefghij`).join('\n'),
      language: 'plaintext', automaticLayout: false, editContext: false,
      glyphMargin: true,
    });
    await new Promise((resolve) => setTimeout(resolve, 150));
    const stages = [{ stage: 'initial', layout: ed2.getLayoutInfo() }];
    for (const opts of [
      { minimap: { side: 'left' } },
      { minimap: { maxColumn: 40 } },
      { minimap: { scale: 2 } },
      { minimap: { renderCharacters: false } },
      { minimap: { enabled: false } },
      { minimap: { enabled: true, side: 'right', maxColumn: 120, scale: 1, renderCharacters: true } },
      { scrollbar: { verticalScrollbarSize: 0 } },
      { scrollbar: { verticalScrollbarSize: 14 } },
    ]) {
      ed2.updateOptions(opts);
      await new Promise((resolve) => setTimeout(resolve, 30));
      stages.push({ stage: JSON.stringify(opts), layout: ed2.getLayoutInfo() });
    }
    // Glyph lanes from decorations and widgets.
    const decoIds = ed2.deltaDecorations([], [
      { range: new api.Range(1, 1, 1, 1), options: { glyphMargin: { position: 1 }, glyphMarginClassName: 'probe-g1' } },
      { range: new api.Range(1, 1, 1, 1), options: { glyphMargin: { position: 3 }, glyphMarginClassName: 'probe-g3' } },
    ]);
    await new Promise((resolve) => setTimeout(resolve, 80));
    stages.push({
      stage: 'glyphDecorations', layout: ed2.getLayoutInfo(),
      glyphEls: [...host2.querySelectorAll('.cgmr')].map((e) => [
        e.className, e.parentElement.className, e.style.left, e.style.width]),
    });
    const hr = host2.getBoundingClientRect();
    const target = (x, y) => {
      const t = ed2.getTargetAtClientPoint(hr.left + x, hr.top + y);
      return t ? {
        type: t.type, mouseColumn: t.mouseColumn, detail: t.detail,
        position: t.position && [t.position.lineNumber, t.position.column],
        range: t.range && String(t.range),
      } : null;
    };
    stages.push({
      stage: 'glyphTargets',
      left: target(2, 10), right: target(30, 10), numbers: target(45, 10),
      minimap: target(900, 100), overview: target(993, 100),
    });
    ed2.deltaDecorations(decoIds, []);
    const mkWidget = (id, lane) => {
      const el = document.createElement('div');
      el.textContent = id;
      return {
        getId: () => id, getDomNode: () => el,
        getPosition: () => ({ lane, range: new api.Range(1, 1, 1, 1) }),
      };
    };
    const w1 = mkWidget('w1', 1);
    const w3 = mkWidget('w3', 3);
    ed2.addGlyphMarginWidget(w1);
    ed2.addGlyphMarginWidget(w3);
    await new Promise((resolve) => setTimeout(resolve, 80));
    stages.push({
      stage: 'glyphWidgets', layout: ed2.getLayoutInfo(),
      widgets: [...host2.querySelectorAll('.glyph-margin-widgets > div')]
        .map((e) => [e.textContent, e.style.left, e.style.width]),
    });
    ed2.removeGlyphMarginWidget(w1);
    ed2.removeGlyphMarginWidget(w3);
    // Content / overlay widget targets and the foreign element.
    const cwEl = document.createElement('div');
    cwEl.style.cssText = 'width:80px;height:30px;background:#888';
    const cw = {
      getId: () => 'probe-cw', getDomNode: () => cwEl,
      getPosition: () => ({
        position: { lineNumber: 2, column: 3 },
        preference: [api.editor.ContentWidgetPositionPreference.BELOW],
      }),
    };
    const owEl = document.createElement('div');
    owEl.style.cssText = 'width:80px;height:30px;background:#888';
    const ow = {
      getId: () => 'probe-ow', getDomNode: () => owEl,
      getPosition: () => ({
        preference: api.editor.OverlayWidgetPositionPreference.TOP_RIGHT_CORNER,
      }),
    };
    ed2.addContentWidget(cw);
    ed2.addOverlayWidget(ow);
    await new Promise((resolve) => setTimeout(resolve, 80));
    const rectOf = (el) => {
      const r = el.getBoundingClientRect();
      return {
        top: Math.round(r.top - hr.top), left: Math.round(r.left - hr.left),
        width: Math.round(r.width), height: Math.round(r.height),
        parent: el.parentElement.className,
      };
    };
    const cwRect = rectOf(cwEl);
    const owRect = rectOf(owEl);
    const foreign = document.createElement('div');
    foreign.style.cssText = 'position:absolute;left:200px;top:50px;width:60px;height:30px;z-index:9999;background:red';
    host2.querySelector('.monaco-editor').append(foreign);
    await new Promise((resolve) => setTimeout(resolve, 30));
    stages.push({
      stage: 'widgetTargets', cwRect, owRect,
      content: target(cwRect.left + 20, cwRect.top + 10),
      overlay: target(owRect.left + 20, owRect.top + 10),
      foreign: target(220, 60),
    });
    foreign.remove();
    ed2.removeContentWidget(cw);
    ed2.removeOverlayWidget(ow);
    // Banner reserved height and first-line/margin DOM geometry.
    const geometry = () => {
      const root = host2.querySelector('.monaco-editor');
      const rr = root.getBoundingClientRect();
      const rel = (el) => {
        if (!el) return null;
        const r = el.getBoundingClientRect();
        return [Math.round(r.left - rr.left), Math.round(r.top - rr.top),
          Math.round(r.width), Math.round(r.height)];
      };
      const margins = [...host2.querySelectorAll('.margin')];
      return {
        margin: rel(margins.find((el) => el.getBoundingClientRect().width > 0)),
        marginOverlays: rel(host2.querySelector('.margin-view-overlays')),
        glyphMargin: rel(host2.querySelector('.glyph-margin')),
        firstLine: rel(host2.querySelector('.view-line')),
        viewLines: rel(host2.querySelector('.view-lines')),
        minimap: rel(host2.querySelector('.minimap')),
        overview: rel(host2.querySelector('.decorationsOverviewRuler')),
        slider: rel(host2.querySelector('.scrollbar.vertical .slider')),
      };
    };
    stages.push({ stage: 'geometryBeforeBanner', geometry: geometry() });
    const banner = document.createElement('div');
    banner.textContent = 'BANNER';
    banner.style.height = '26px';
    ed2.setBanner(banner, 26);
    await new Promise((resolve) => setTimeout(resolve, 100));
    const rootRect = host2.querySelector('.monaco-editor').getBoundingClientRect();
    stages.push({
      stage: 'banner', layout: ed2.getLayoutInfo(),
      bannerParentIsHost: banner.parentElement === host2,
      rootTop: Math.round(rootRect.top - hr.top),
      rootHeight: Math.round(rootRect.height),
      scrollHeight: ed2.getScrollHeight(),
      geometry: geometry(),
    });
    ed2.setBanner(null, 0);
    await new Promise((resolve) => setTimeout(resolve, 100));
    stages.push({
      stage: 'bannerCleared', layout: ed2.getLayoutInfo(),
      scrollHeight: ed2.getScrollHeight(),
      geometry: geometry(),
    });
    ed2.dispose();
    host2.remove();
    return stages;
  });

  record('actionMetadata', () => {
    // `ICommandMetadata` / `ILocalizedString`: the metadata the
    // built-in actions register with, by id (supported or not).
    const ids = [
      'editor.action.selectToBracket', 'editor.action.pasteAs',
      'editor.actions.findWithArgs', 'editor.unfold', 'editor.fold',
      'editor.action.inlineSuggest.trigger', 'editor.action.showHover',
      'editor.action.showDefinitionPreviewHover',
      'editor.action.scrollUpHover', 'editor.action.scrollDownHover',
      'editor.action.scrollLeftHover', 'editor.action.scrollRightHover',
      'editor.action.pageUpHover', 'editor.action.pageDownHover',
      'editor.action.goToTopHover', 'editor.action.goToBottomHover',
      'editor.action.indentationToSpaces', 'editor.action.indentationToTabs',
      'editor.action.indentUsingTabs', 'editor.action.indentUsingSpaces',
      'editor.action.changeTabDisplaySize', 'editor.action.detectIndentation',
      'editor.action.reindentlines', 'editor.action.reindentselectedlines',
      'editor.action.focusNextCursor', 'editor.action.focusPreviousCursor',
      'deleteInsideWord', 'editor.action.refactor',
      'editor.action.sourceAction', 'editor.action.organizeImports',
      'editor.action.hideColorPicker',
      'editor.action.insertColorWithStandaloneColorPicker',
      'editor.action.quickFix', 'editor.action.rename',
    ];
    return Object.fromEntries(ids.map((id) => [
      id, ed.getAction(id)?.metadata ?? null,
    ]));
  });

  await recordAsync('actionOrderAndCodeActionSupported', async () => {
    const host3 = document.createElement('div');
    host3.style.cssText = 'width:600px;height:300px';
    document.body.append(host3);
    const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    const flags = (editor) => [
      'refactor', 'sourceAction', 'organizeImports', 'autoFix', 'fixAll',
    ].map((id) => editor.getAction(`editor.action.${id}`)?.isSupported());
    const stages = {};
    const plain = api.editor.create(host3, {
      value: 'hello world\nsecond', language: 'plaintext',
      minimap: { enabled: false }, editContext: false,
    });
    const hashIds = (ids) => {
      let hash = 0;
      for (const ch of ids.join('\n')) hash = (hash * 31 + ch.codePointAt(0)) >>> 0;
      return [ids.length, hash, ids[0], ids.at(-1)];
    };
    stages.plainOrder = hashIds(plain.getActions().map((a) => a.id));
    stages.plainSupported = hashIds(plain.getSupportedActions().map((a) => a.id));
    stages.plainFlags = flags(plain);
    const registration = api.languages.registerCodeActionProvider('plaintext', {
      provideCodeActions: () => ({ actions: [], dispose() {} }),
    }, {
      providedCodeActionKinds: [
        'refactor.extract', 'source.organizeImports', 'quickfix', 'source.fixAll'],
    });
    stages.customImmediate = flags(plain);
    await sleep(300);
    stages.customSettled = flags(plain);
    stages.customSupported = hashIds(plain.getSupportedActions().map((a) => a.id));
    registration.dispose();
    stages.customDisposed = flags(plain);
    plain.addAction({ id: 'probe.custom', label: 'Probe Custom', run() {} });
    stages.customActionTail = plain.getActions().map((a) => a.id.replace(/:\d+:/, ':N:')).slice(-2);
    plain.dispose();
    host3.remove();
    return stages;
  });

  // -- ICommand / builder / cursor-state computer -------------------------
  record('executeCommand', () => {
    let seen = null;
    ed.executeCommand('probe', {
      getEditOperations: (m, builder) => {
        seen = { builderKeys: keys(builder) };
        builder.addEditOperation(new api.Range(1, 1, 1, 1), 'Y');
        seen.trackedIdType = typeof builder.trackSelection(
          new api.Selection(1, 1, 1, 3));
      },
      computeCursorState: (m, helper) => {
        seen.helperKeys = keys(helper);
        seen.inverse = helper.getInverseEditOperations()
          .map((o) => keys(o));
        return new api.Selection(1, 2, 1, 2);
      },
    });
    return {
      seen, firstLine: model.getLineContent(1).slice(0, 3),
      position: String(ed.getPosition()),
    };
  });

  // -- Context key, action descriptor, command descriptor -----------------
  record('contextKey', () => {
    const ck = ed.createContextKey('probeKey', false);
    const before = ck.get();
    ck.set(true);
    const after = ck.get();
    ck.reset();
    return { methods: ['set','reset','get'].map((n) => typeof ck[n]), before, after, reset: ck.get() };
  });
  record('actionDescriptor', () => {
    let ran = 0;
    const d = ed.addAction({
      id: 'probe.action', label: 'Probe Action',
      precondition: 'probeKey',
      keybindings: [api.KeyMod.CtrlCmd | api.KeyCode.KeyP],
      contextMenuGroupId: 'navigation', contextMenuOrder: 1,
      run: () => { ran++; },
    });
    const action = ed.getAction('probe.action');
    const result = {
      keys: publicKeys(action).filter((k) => typeof action[k] !== 'function'), label: action.label, alias: action.alias,
      isSupportedType: typeof action.isSupported,
      runType: typeof action.run,
      metadata: String(action.metadata),
      isSupported: action.isSupported(),
    };
    return action.run().then(() => {
      d.dispose();
      return { ...result, ran, afterDispose: ed.getAction('probe.action') };
    });
  });
  await recordAsync('actionDescriptorAsync', async () => out.actionDescriptor);
  delete out.actionDescriptor;
  out.actionDescriptor = await out.actionDescriptorAsync;
  delete out.actionDescriptorAsync;
  record('commandDescriptor', () => {
    let ran = null;
    const d = api.editor.addCommand({
      id: 'probe.command',
      run: (...args) => { ran = args.length; },
    });
    const rule = api.editor.addKeybindingRule({
      keybinding: api.KeyMod.CtrlCmd | api.KeyCode.KeyJ,
      command: 'probe.command', when: 'editorTextFocus',
    });
    ed.trigger('api', 'probe.command');
    const result = { ran, dispose: typeof d.dispose, ruleDispose: typeof rule.dispose };
    d.dispose();
    rule.dispose();
    return result;
  });
  record('editorOpener', () => {
    const d = api.editor.registerEditorOpener({
      openCodeEditor: () => false,
    });
    const result = { dispose: typeof d.dispose };
    d.dispose();
    return result;
  });

  // -- Decorations: ThemeColor, InjectedTextOptions, collection ----------
  record('decorationOptions', () => {
    const ids = ed.deltaDecorations([], [{
      range: new api.Range(1, 1, 1, 3),
      options: {
        inlineClassName: 'probe',
        minimap: { color: { id: 'editorError.foreground' }, position: 1 },
        overviewRuler: {
          color: { id: 'editorError.foreground' }, position: 1,
        },
        glyphMarginClassName: 'probe-glyph',
        before: { content: '>>', inlineClassName: 'probe-before' },
        after: { content: '<<', cursorStops: 1 },
      },
    }]);
    const found = ed.getDecorationsInRange(new api.Range(1, 1, 1, 10))
      .filter((d) => ids.includes(d.id));
    const result = found.map((d) => ({
      shape: ['id', 'ownerId', 'range', 'options'].map((n) => n in d), optionsKeys: keys(d.options),
      minimap: d.options.minimap, overviewRuler: d.options.overviewRuler,
      before: d.options.before, after: d.options.after,
    }));
    ed.deltaDecorations(ids, []);
    return result;
  });
  record('decorationsCollection', () => {
    const c = ed.createDecorationsCollection([{
      range: new api.Range(1, 1, 1, 2), options: { inlineClassName: 'x' },
    }]);
    const result = {
      methods: ['getRange','getRanges','has','set','append','clear'].map((n) => typeof c[n]), length: c.length, range: String(c.getRange(0)),
      ranges: c.getRanges().map(String), onDidChange: typeof c.onDidChange,
    };
    c.clear();
    return { ...result, afterClear: c.length };
  });

  // -- View state, contribution, snapshot ---------------------------------
  record('viewState', () => {
    const state = ed.saveViewState();
    const result = {
      keys: keys(state), cursorState: state.cursorState,
      viewStateKeys: keys(state.viewState),
      contributionsKeys: keys(state.contributionsState).filter((k) => k !== 'editor.contrib.findController'),
    };
    ed.restoreViewState(state);
    return result;
  });
  record('contribution', () => {
    const c = ed.getContribution('editor.contrib.folding');
    return { present: !!c, hasDispose: typeof c?.dispose };
  });
  record('snapshot', () => {
    const snapshot = model.createSnapshot();
    const chunks = [];
    let chunk = snapshot.read();
    while (chunk !== null) {
      chunks.push(chunk.length);
      chunk = snapshot.read();
    }
    return { read: typeof snapshot.read, chunks: chunks.length > 0 };
  });

  // -- Markers with related information ------------------------------------
  record('markers', () => {
    api.editor.setModelMarkers(model, 'probe', [{
      severity: api.MarkerSeverity.Error, message: 'boom',
      startLineNumber: 1, startColumn: 1, endLineNumber: 1, endColumn: 3,
      relatedInformation: [{
        resource: model.uri, message: 'here',
        startLineNumber: 2, startColumn: 1, endLineNumber: 2, endColumn: 4,
      }],
      tags: [api.MarkerTag.Deprecated],
    }]);
    const markers = api.editor.getModelMarkers({ resource: model.uri });
    const result = markers.map((m) => ({
      keys: keys(m), related: m.relatedInformation?.map((r) => ({
        keys: keys(r), message: r.message,
        startLineNumber: r.startLineNumber,
      })),
    }));
    api.editor.setModelMarkers(model, 'probe', []);
    return result;
  });

  // -- Widgets --------------------------------------------------------------
  record('widgets', () => {
    const seen = {};
    const content = {
      getId: () => 'probe.content',
      getDomNode: () => document.createElement('div'),
      getPosition: () => ({
        position: { lineNumber: 1, column: 1 }, preference: [1],
      }),
      afterRender: (position, coordinate) => {
        seen.contentAfter = { position: shape(position), coordinate };
      },
    };
    ed.addContentWidget(content);
    ed.layoutContentWidget(content);
    ed.removeContentWidget(content);
    const overlay = {
      getId: () => 'probe.overlay',
      getDomNode: () => document.createElement('div'),
      getPosition: () => ({ preference: 0, stackOrdinal: 1 }),
    };
    ed.addOverlayWidget(overlay);
    ed.layoutOverlayWidget(overlay);
    ed.removeOverlayWidget(overlay);
    const glyph = {
      getId: () => 'probe.glyph',
      getDomNode: () => document.createElement('div'),
      getPosition: () => ({
        lane: 1, range: new api.Range(1, 1, 1, 1), zIndex: 10,
      }),
    };
    ed.addGlyphMarginWidget(glyph);
    ed.layoutGlyphMarginWidget(glyph);
    ed.removeGlyphMarginWidget(glyph);
    return seen;
  });

  // -- Model events and language configuration ------------------------------
  await recordAsync('languageConfigurationEvent', async () => {
    let fired = 0;
    const d = ed.onDidChangeModelLanguageConfiguration(() => { fired++; });
    const registration = api.languages.setLanguageConfiguration(
      'javascript', { comments: { lineComment: '//' } });
    await new Promise((resolve) => setTimeout(resolve, 20));
    registration.dispose();
    d.dispose();
    return { fired: fired > 0 };
  });

  // -- Colorizer options ------------------------------------------------------
  await recordAsync('colorize', async () => ({
    html: await api.editor.colorize('const x = 1;', 'javascript',
      { tabSize: 2 }),
  }));
  await recordAsync('colorizeElement', async () => {
    const node = document.createElement('div');
    node.setAttribute('data-lang', 'javascript');
    node.textContent = 'const y = 2;';
    document.body.append(node);
    await api.editor.colorizeElement(node, { theme: 'vs', mimeType: 'text/javascript' });
    const result = { className: node.className, hasSpans: !!node.querySelector('span') };
    node.remove();
    api.editor.setTheme('vs-dark');
    return result;
  });

  // -- Standalone construction options -----------------------------------------
  record('standaloneOptions', () => {
    const host2 = document.createElement('div');
    document.body.append(host2);
    const ed2 = api.editor.create(host2, {
      value: 'hello', language: 'plaintext', theme: 'hc-black',
      dimension: { width: 400, height: 200 },
      ariaLabel: 'Probe editor', readOnly: true,
      readOnlyMessage: { value: '**readonly**', isTrusted: true },
      lineNumbers: 'relative', wordWrap: 'on', minimap: { enabled: false },
      padding: { top: 4, bottom: 6 },
      quickSuggestions: { other: 'on', comments: 'off', strings: 'off' },
      autoClosingBrackets: 'never', autoSurround: 'never',
      mouseMiddleClickAction: 'openLink',
      rulers: [{ column: 80, color: '#f00' }],
      scrollbar: { vertical: 'hidden', horizontalScrollbarSize: 8 },
      suggest: { showMethods: false },
      guides: { indentation: false },
      bracketPairColorization: { enabled: false },
      dropIntoEditor: { enabled: false },
      pasteAs: { enabled: false },
      find: { loop: false },
      markdownImages: { allowedOrigins: ['https://example.com'] },
    });
    const result = {
      rawKeys: keys(ed2.getRawOptions()).filter((k) => k !== 'inlineCompletionsAccessibilityVerbose'),
      ariaLabel: ed2.getOption(api.editor.EditorOption.ariaLabel),
      lineNumbers: ed2.getOption(api.editor.EditorOption.lineNumbers),
      padding: ed2.getOption(api.editor.EditorOption.padding),
      quickSuggestions: ed2.getOption(
        api.editor.EditorOption.quickSuggestions),
      scrollbarVertical: ed2.getOption(
        api.editor.EditorOption.scrollbar).vertical,
      rulers: ed2.getOption(api.editor.EditorOption.rulers),
      layoutWidth: ed2.getLayoutInfo().width,
    };
    ed2.dispose();
    host2.remove();
    api.editor.setTheme('vs-dark');
    return result;
  });

  // -- Top-level shape interfaces ---------------------------------------------
  record('cancellationToken', () => {
    const source = new api.CancellationTokenSource();
    const token = source.token;
    let fired = 0;
    const d = token.onCancellationRequested(() => { fired++; });
    const before = token.isCancellationRequested;
    source.cancel();
    const result = {
      before, after: token.isCancellationRequested,
      fired, dispose: typeof d.dispose,
      onCancellationRequested: typeof token.onCancellationRequested,
    };
    source.dispose();
    return result;
  });
  record('uriComponents', () => {
    const uri = api.Uri.from({
      scheme: 'file', authority: '', path: '/tmp/x.ts',
      query: 'q=1', fragment: 'frag',
    });
    return { text: uri.toString(), json: uri.toJSON() };
  });
  record('positionRangeSelection', () => ({
    isIPosition: api.Position.isIPosition({ lineNumber: 1, column: 2 }),
    liftPosition: String(api.Position.lift({ lineNumber: 1, column: 2 })),
    isIRange: api.Range.isIRange({
      startLineNumber: 1, startColumn: 1, endLineNumber: 2, endColumn: 3,
    }),
    liftRange: String(api.Range.lift({
      startLineNumber: 1, startColumn: 1, endLineNumber: 2, endColumn: 3,
    })),
    isISelection: api.Selection.isISelection({
      selectionStartLineNumber: 1, selectionStartColumn: 1,
      positionLineNumber: 2, positionColumn: 3,
    }),
    liftSelection: String(api.Selection.liftSelection({
      selectionStartLineNumber: 1, selectionStartColumn: 1,
      positionLineNumber: 2, positionColumn: 3,
    })),
  }));
  record('emitterEvent', () => {
    const emitter = new api.Emitter();
    let seen = null;
    const d = emitter.event((e) => { seen = e; });
    emitter.fire(42);
    d.dispose();
    emitter.fire(43);
    emitter.dispose();
    return { seen, dispose: typeof d.dispose };
  });

  // -- Diff editor: line changes and view model --------------------------------
  await recordAsync('diffLineChanges', async () => {
    const host3 = document.createElement('div');
    host3.style.cssText = 'width:600px;height:300px';
    document.body.append(host3);
    const diff = api.editor.createDiffEditor(host3, {});
    const original = api.editor.createModel('a\nb\nc');
    const modified = api.editor.createModel('a\nx\nc\nd');
    diff.setModel({ original, modified });
    const viewModel = diff.createViewModel({ original, modified });
    await viewModel.waitForDiff();
    await new Promise((resolve) => setTimeout(resolve, 100));
    const changes = diff.getLineChanges();
    const result = {
      viewModelShape: ['model', 'waitForDiff', 'dispose', 'activeMovedText',
        'unchangedRegions'].map((n) => n in viewModel),
      viewModelModelKeys: keys(viewModel.model),
      changes: changes?.map((c) => ({
        keys: keys(c),
        originalStartLineNumber: c.originalStartLineNumber,
        originalEndLineNumber: c.originalEndLineNumber,
        modifiedStartLineNumber: c.modifiedStartLineNumber,
        modifiedEndLineNumber: c.modifiedEndLineNumber,
        charChanges: c.charChanges?.map((cc) => keys(cc)),
      })),
    };
    viewModel.dispose();
    diff.dispose();
    original.dispose();
    modified.dispose();
    host3.remove();
    return result;
  });

  ed.dispose();
  host.remove();
  return out;
}

module.exports = { describeFull };
