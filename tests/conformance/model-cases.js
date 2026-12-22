// The cases of model-run.cjs. Each one gets the tools of model-page.html, and logs what it does.

const TEXT = 'function f(a) {\n\tif (a) {\n\t\treturn [1, 2];  \n\t}\n}\n\n  é😀 word_1 end\n';

const range = (a, b, c, d) => ({ startLineNumber: a, startColumn: b, endLineNumber: c, endColumn: d });
const edit = (a, b, c, d, text, more) => ({ range: range(a, b, c, d), text, ...more });

// The suggestions are not ported, and Monaco tokenizes the line to see whether to show them.
const QUIET = { matchBrackets: 'never', folding: false, quickSuggestions: false, suggestOnTriggerCharacters: false, wordBasedSuggestions: 'off', parameterHints: { enabled: false } };

// The runner gives the first seed of the random cases, and how many there are.
const parameters = new URLSearchParams(location.search);
const SEED = Number(parameters.get('seed') ?? 0);
const COUNT = Number(parameters.get('count') ?? 24);

const HARD_SEEDS = [100, 101, 220, 233, 250, 260, 268, 391, 515, 550, 560, 676, 10223, 10286, 10363, 125, 473, 20066, 20093, 30362];

/** A small random generator, so that both sides do the same. */
function random(seed) {
  let state = seed;
  const next = () => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return state / 2 ** 32;
  };
  const int = (n) => Math.floor(next() * n);
  return { int, pick: (list) => list[int(list.length)] };
}

export const cases = [
  {
    name: 'enums',
    run({ api, log }) {
      const { editor } = api;
      for (const name of [
        'CursorChangeReason', 'DefaultEndOfLine', 'EndOfLinePreference', 'EndOfLineSequence', 'GlyphMarginLane',
        'InjectedTextCursorStops', 'MinimapPosition', 'MinimapSectionHeaderStyle', 'OverviewRulerLane',
        'PositionAffinity', 'TextDirection', 'TrackedRangeStickiness', 'EditorType',
      ]) log(name, editor[name]);
      for (const name of ['SelectionDirection', 'MarkerTag']) log(name, api[name]);
      const { Hint, Info, Warning, Error: error } = api.MarkerSeverity;
      log('MarkerSeverity', Hint, Info, Warning, error, api.MarkerSeverity[8]);
    },
  },
  {
    name: 'uris',
    run({ api, log, call }) {
      const { Uri } = api;
      for (const text of [
        'file:///a/b.js', 'file:///C:/x y/ü.ts?q=1#f', 'http://User:pw@Host.com:80/A/b%20c?x=%26&y#z', 'inmemory://model/1',
        'untitled:Untitled-1', '/no/scheme', 'data:text/plain;label:a.py;base64,xx', '', 'x:y//z', 'a b:c', 'x://h?q',
      ]) {
        const uri = call(`parse ${text}`, () => Uri.parse(text));
        if (!uri) continue;
        log('parts', uri.scheme, uri.authority, uri.path, uri.query, uri.fragment, uri.fsPath, uri.toString(true));
        log('json', JSON.stringify(uri));
        log('with', uri.with({ fragment: 'n' }), uri.with({ query: null }) === uri, uri.with({}) === uri);
      }
      for (const path of ['/a/b c.txt', '//server/share/x', 'relative', '/c:/x', '/a#b?c', '\\a\\b']) {
        const uri = Uri.file(path);
        log('file', uri, uri.fsPath, uri.path);
      }
      call('join', () => Uri.joinPath(Uri.file('/a/b/'), '../c', './d/', 'e'));
      call('join nothing', () => Uri.joinPath(Uri.parse('x:'), 'a'));
      call('from', () => Uri.from({ scheme: 'http', authority: 'h', path: 'p' }));
      call('from bad path', () => Uri.from({ scheme: 'x', path: '//p' }));
      call('from bad scheme', () => Uri.from({ scheme: 'x y' }));
      call('from bad authority', () => Uri.from({ scheme: 'x', authority: 'a', path: 'p' }));
      call('strict', () => Uri.parse('/x', true));
      call('revive', () => Uri.revive(JSON.parse(JSON.stringify(Uri.parse('file:///x?y')))));
      log('isUri', Uri.isUri(Uri.file('/x')), Uri.isUri({}), Uri.isUri(null));
    },
  },
  {
    name: 'positions, ranges and selections',
    run({ api, log }) {
      const { Position, Range, Selection } = api;
      const p = new Position(3, 5);
      log('position', p.with(4), p.delta(-9, 2), p.isBefore(new Position(3, 6)), p.isBeforeOrEqual(p), p.clone(), `${p}`,
        p.toJSON(), Position.compare(p, new Position(1, 1)), Position.lift({ lineNumber: 1, column: 2 }), Position.isIPosition({}));
      const r = new Range(4, 5, 2, 3);
      const s = new Range(3, 1, 6, 1);
      log('range', r, r.isEmpty(), r.containsPosition(p), r.containsRange(s), r.strictContainsRange(s), r.plusRange(s),
        r.intersectRanges(s), r.intersectRanges(new Range(9, 1, 9, 2)), r.equalsRange(r), r.getEndPosition(),
        r.setEndPosition(9, 9), r.setStartPosition(1, 1), r.collapseToStart(), r.collapseToEnd(), r.delta(2), `${r}`,
        r.isSingleLine(), r.toJSON());
      log('static', Range.fromPositions(p), Range.lift(null), Range.isIRange(r), Range.areIntersectingOrTouching(r, s),
        Range.areIntersecting(r, s), Range.areOnlyIntersecting(r, s), Range.compareRangesUsingStarts(r, s),
        Range.compareRangesUsingEnds(r, s), Range.spansMultipleLines(r));
      const q = new Selection(4, 5, 2, 3);
      log('selection', q, `${q}`, q.getDirection(), q.setEndPosition(9, 9), q.setStartPosition(1, 1), q.getPosition(),
        q.getSelectionStart(), q.equalsSelection(q), Selection.fromPositions(p), Selection.fromRange(r, 1),
        Selection.liftSelection(q), Selection.selectionsArrEqual([q], [q]), Selection.isISelection(r),
        Selection.createWithDirection(1, 2, 3, 4, 1), q.startLineNumber);
    },
  },
  {
    name: 'emitter',
    async run({ api, log, settle }) {
      const a = new api.Emitter();
      const seen = (name) => (v) => log(name, v);
      const first = a.event(seen('first'));
      const list = [];
      a.event(function listener(v) { log('this', this.x, v); }, { x: 1 }, list);
      const second = a.event((v) => {
        log('second', v);
        if (v === 1) {
          first.dispose();
          second.dispose();
          a.event(seen('late'));
          a.fire(2);
        }
      });
      a.event(() => { throw new Error('from a listener'); });
      a.event(seen('last'));
      a.fire(1);
      a.fire(3);
      log('list', list.length);
      list[0].dispose();
      list[0].dispose();
      a.fire(4);
      a.dispose();
      a.fire(5);
      a.event(seen('never')).dispose();
      await settle(20);
    },
  },
  ...[
    ['plain', TEXT], ['CRLF', 'a\r\nb\r\n'], ['mixed line endings', 'a\r\nb\nc\rd'], ['empty', ''], ['a byte order mark', '\ufeffx\ny'],
    ['a lone surrogate', 'a\ud83dz\n\ude00'], ['no string', null],
  ].map(([name, text]) => ({
    name: `reading: ${name}`,
    run({ model: create, call, log, api }) {
      const m = create(text, 'javascript');
      log('ids', m.id, m.uri, `${m}`);
      for (const eol of [undefined, 0, 1, 2]) {
        for (const bom of [undefined, true]) {
          call(`value ${eol} ${bom}`, () => [m.getValue(eol, bom), m.getValueLength(eol, bom)]);
        }
        for (const r of [range(1, 2, 3, 1), range(0, 0, 99, 99), range(7, 5, 7, 6), range(3, 1, 1, 2), range(1, 1, 1, 1)]) {
          call(`range ${eol}`, () => [m.getValueInRange(r, eol), m.getValueLengthInRange(r, eol), m.getCharacterCountInRange(r, eol)]);
        }
      }
      call('bad eol', () => m.getValueInRange(range(1, 1, 1, 2), 7));
      const lines = m.getLineCount();
      log('lines', lines, m.getLinesContent(), m.getEOL(), m.getEndOfLineSequence(), m.getFullModelRange());
      for (const line of [0, 1, 3, 7, lines, lines + 1, -1]) {
        for (const name of [
          'getLineContent', 'getLineLength', 'getLineMinColumn', 'getLineMaxColumn', 'getLineFirstNonWhitespaceColumn',
          'getLineLastNonWhitespaceColumn',
        ]) call(`${name}(${line})`, () => m[name](line));
      }
      for (const [line, column] of [
        [1, 1], [0, 5], [1, 0], [2, 99], [99, 1], [7, 4], [7, 5], [7, 6], [1.5, 2.7], [NaN, 3], [undefined, undefined],
        ['2', '2'], [-3, -3], [Infinity, 1], [1, Infinity], [1, 3],
      ]) {
        const position = { lineNumber: line, column };
        call(`position ${line},${column}`, () => [
          m.validatePosition(position), m.getOffsetAt(position), m.modifyPosition(position, 3), m.modifyPosition(position, -4),
          m.getWordAtPosition(position), m.getWordUntilPosition(position),
        ]);
      }
      for (const offset of [-1, 0, 1, 5, 40, 63, 64, 1e9, 2.5]) call(`offset ${offset}`, () => m.getPositionAt(offset));
      for (const r of [
        range(1, 1, 1, 1), range(7, 5, 7, 5), range(7, 4, 7, 5), range(7, 5, 7, 7), range(2, 1, 1, 1), range(1, 1, 99, 1),
        range(1.5, 1, 2, 1), range(undefined, 1, 2, 1), range(1, 2, 1, 3), range(1, 3, 1, 3),
      ]) call('valid range', () => [m.isValidRange(r), m.validateRange(r)]);
      const good = new api.Range(1, 1, 1, 1);
      const caret = new api.Position(1, 1);
      log('same objects', m.validateRange(good) === good, m.validatePosition(caret) === caret,
        m.validateRange(new api.Selection(1, 1, 1, 1)) instanceof api.Selection);
      for (const bom of [false, true]) {
        const snapshot = m.createSnapshot(bom);
        log('snapshot', snapshot.read(), snapshot.read(), snapshot.read());
      }
      log('normalize', m.normalizeIndentation('\t  \t x\t'), m.getOptions(), m.getOptions().originalIndentSize);
    },
  })),
  {
    name: 'snapshots of a long text',
    run({ model: create, log, api }) {
      const m = create('0123456789abcde\n'.repeat(20000));
      m.applyEdits([edit(5, 3, 9, 2, 'x'.repeat(70000)), edit(800, 1, 800, 1, 'y')]);
      const snapshot = m.createSnapshot();
      let text = '';
      for (let chunk = snapshot.read(); chunk !== null; chunk = snapshot.read()) text += chunk;
      log('same', text === m.getValue(), text.length);
      const copy = create(m.createSnapshot(), 'javascript');
      log('copy', copy.getValueLength(), copy.getValue() === text);
      copy.setValue(create('a\r\nb').createSnapshot());
      log('set', copy.getValue(), copy.getEOL());
      try {
        api.editor.createModel(m.createSnapshot()).dispose();
      } catch (e) {
        // Monaco's code is minified, so its message has another name.
        log('no language', e instanceof TypeError);
      }
    },
  },
  {
    name: 'languages',
    run({ model: create, log, call, api }) {
      const { editor } = api;
      for (const [text, language, uri] of [
        ['x', 'javascript'], ['x', 'text/x-python'], ['x', 'text/javascript'], ['x', 'nothing'], ['x', ''], ['x', undefined],
        ['x', null], ['x', undefined, 'file:///a/b.py'], ['x', undefined, 'file:///a/B.HTML'], ['x', undefined, 'http://h/a/b.css?x=y.js'],
        ['x', undefined, 'inmemory://m/a.json'], ['x', undefined, 'file:///a/jakefile'], ['x', undefined, 'file:///a/Dockerfile'],
        ['x', undefined, 'file:///a/config'], ['x', undefined, 'file:///x.pp'], ['x', undefined, 'file:///x.d.ts'],
        ['#!/usr/bin/env node\nx', undefined, 'file:///a/run'], ['#!/usr/bin/env node\nx', undefined],
        ['#!/usr/bin/python3.2', undefined, 'file:///a/run2'], ['<?xml version="1.0"?>', undefined, 'file:///a/run3'],
        ['\ufeff<?xml ?>', undefined, 'file:///a/run4'], ['x <svg', undefined, 'file:///a/run5'], ['', undefined, 'file:///a/run6'],
        ['x', undefined, 'data:text/plain;label:a.py;base64,xx'], ['x', undefined, 'data:text/plain,x.py'],
        ['x', undefined, 'vscode-notebook-cell:/a/b.py'], ['x', 'css', 'file:///a/c.py'], ['x', undefined, 'file:///a/.js'],
        ['x', undefined, 'file:///a/js'], ['x', undefined, 'untitled:a.py'], ['x', 'text/x-unknown', 'file:///q.py'],
        ['x', 'application/json'], ['x', 'text/x-go'], ['x', 'text/plain'],
      ]) {
        const m = create(text, language, uri);
        log(`${language} ${uri}`, m.getLanguageId());
        m.dispose();
      }
      const m = create('x', 'css');
      for (const id of ['javascript', 'text/html', 'unknown', '', undefined, 'python']) {
        call(`set ${id}`, () => editor.setModelLanguage(m, id));
        log('is', m.getLanguageId());
      }
    },
  },
  {
    name: 'language events',
    async run(t) {
      const m = t.model('if (a) { b }', 'javascript');
      t.watchService();
      t.watchModel(m, 'm');
      t.api.editor.setModelLanguage(m, 'javascript');
      t.api.editor.setModelLanguage(m, 'yaml');
      t.log('options', m.getOptions());
      t.api.editor.setModelLanguage(m, 'go');
      t.log('options', m.getOptions());
      await t.settle();
      t.log('done', m.getVersionId());
    },
  },
  {
    name: 'the model service',
    async run(t) {
      const { editor, Uri } = t.api;
      t.watchService();
      const a = t.model('a', 'css', 'file:///one');
      const b = t.model('b', 'css');
      t.log('all', editor.getModels(), editor.getModel(a.uri) === a, editor.getModel(Uri.parse('file:///two')));
      t.log('by parts', editor.getModel(Uri.parse('file:///one')) === a, editor.getModel(b.uri) === b);
      t.call('again', () => editor.createModel('c', 'css', Uri.parse('file:///one')));
      t.log('all', editor.getModels());
      a.onWillDispose(() => t.log('listener', a.isDisposed(), a.getValue(), editor.getModel(a.uri)));
      a.dispose();
      t.log('all', editor.getModels(), a.isDisposed());
      a.dispose();
      const c = t.model('c', 'css', 'file:///one');
      t.log('new', c, c.id);
    },
  },
  {
    name: 'a disposed model',
    run(t) {
      const m = t.model('some text', 'css');
      t.watchModel(m, 'm');
      m.dispose();
      const r = range(1, 1, 1, 2);
      const p = { lineNumber: 1, column: 1 };
      for (const [name, ...args] of [
        ['getValue'], ['getValueLength'], ['getVersionId'], ['getAlternativeVersionId'], ['getOptions'], ['getLineCount'],
        ['getLineContent', 1], ['getLinesContent'], ['getEOL'], ['getEndOfLineSequence'], ['getLineMinColumn', 1],
        ['getLineMaxColumn', 1], ['getFullModelRange'], ['validatePosition', p], ['validateRange', r], ['isValidRange', r],
        ['getOffsetAt', p], ['getPositionAt', 1], ['modifyPosition', p, 1], ['findMatches', 'a', false, false, false, null, false],
        ['findNextMatch', 'a', p, false, false, null, false], ['getLanguageId'], ['getWordAtPosition', p],
        ['deltaDecorations', [], []], ['deltaDecorations', [], [{ range: r, options: {} }]], ['getDecorationRange', 'x'],
        ['getDecorationOptions', 'x'], ['getLineDecorations', 1], ['getLineDecorations', 0], ['getAllDecorations'],
        ['getOverviewRulerDecorations'], ['normalizeIndentation', ' x'], ['updateOptions', { tabSize: 3 }],
        ['detectIndentation', true, 2], ['pushStackElement'], ['popStackElement'], ['applyEdits', []], ['pushEOL', 1],
        ['pushEditOperations', null, [], null], ['setEOL', 1], ['setValue', 'x'], ['undo'], ['redo'], ['canUndo'], ['canRedo'],
        ['isAttachedToEditor'], ['getInjectedTextDecorations'], ['getAllMarginDecorations'],
      ]) t.call(name, () => m[name](...args));
      t.call('snapshot', () => m.createSnapshot().read());
      m.onDidChangeContent(() => {}).dispose();
      t.log('uri', m.uri, m.id);
    },
  },
  {
    name: 'searching',
    run({ model: create, call, api }) {
      const m = create(TEXT, 'javascript');
      const separators = '`~!@#$%^&*()-=+[{]}\\|;:\'",.<>/?';
      const p = { lineNumber: 3, column: 4 };
      for (const [text, regex, matchCase, words, capture] of [
        ['a', false, false, null, false], ['A', false, true, null, true], ['return', false, false, separators, true],
        ['(\\w+)_(\\d)(x)?', true, false, null, true], ['\\n\\t', true, false, null, false], ['}\n', false, false, null, false],
        ['[', true, false, null, false], ['', false, false, null, false], ['^', true, false, null, true], ['wor', false, false, separators, false],
      ]) {
        const more = [regex, matchCase, words, capture];
        call(`all ${text}`, () => m.findMatches(text, false, ...more));
        call(`two of ${text}`, () => m.findMatches(text, true, ...more, 2));
        call(`in a range ${text}`, () => m.findMatches(text, range(2, 1, 4, 1), ...more));
        call(`in ranges ${text}`, () => m.findMatches(text, [range(3, 1, 4, 3), range(1, 1, 1, 9), range(4, 1, 5, 1)], ...more));
        call(`no scope ${text}`, () => m.findMatches(text, null, ...more));
        call(`next ${text}`, () => m.findNextMatch(text, p, ...more));
        call(`previous ${text}`, () => m.findPreviousMatch(text, p, ...more));
      }
      call('no ranges', () => m.findMatches('a', [], false, false, null, false));
      call('undefined', () => m.findMatches('a', undefined, false, false, null, false).length);
      call('class', () => m.findNextMatch('a', p, false, false, null, false) instanceof api.editor.FindMatch);
    },
  },
  {
    name: 'options',
    run(t) {
      const m = t.model('\tx\n\ty\n\t\tz\n', 'css');
      t.watchModel(m, 'm');
      t.log('created', m.getOptions());
      for (const options of [
        { tabSize: 2 }, { tabSize: 2 }, { indentSize: 3 }, { indentSize: 'tabSize' }, { tabSize: 8, insertSpaces: true },
        { trimAutoWhitespace: false }, { bracketColorizationOptions: { enabled: false, independentColorPoolPerBracketType: true } },
        {}, { tabSize: 0 }, { tabSize: -4 }, { tabSize: 2.9 }, { insertSpaces: 0 }, { tabSize: 'x' }, { indentSize: 0 },
      ]) {
        t.call(`update ${JSON.stringify(options)}`, () => m.updateOptions(options));
        t.log('options', m.getOptions(), m.getOptions().originalIndentSize, m.normalizeIndentation('\t   x'));
      }
      m.detectIndentation(true, 4);
      t.log('detected', m.getOptions());
      t.model('').detectIndentation(false, 7);
      t.log('class', m.getOptions() instanceof t.api.editor.TextModelResolvedOptions, m.getOptions() === m.getOptions());
    },
  },
  {
    name: 'edits without history',
    run(t) {
      const m = t.model(TEXT, 'javascript');
      t.watchModel(m, 'm');
      for (const edits of [
        [edit(1, 1, 1, 1, 'x')], [edit(1, 1, 1, 2, null)], [edit(2, 1, 3, 1, 'a\r\nb\n'), edit(1, 3, 1, 5, '')], [],
        [edit(1, 1, 1, 1, '')], [edit(1, 2, 1, 2, 'p', { forceMoveMarkers: true }), edit(1, 2, 1, 2, 'q', { identifier: 'id' })],
        [edit(1, 1, 1, 5, 'x'), edit(1, 3, 1, 6, 'y')], [edit(7, 4, 7, 5, 'z')], [edit(99, 1, 100, 1, 'end\n')],
        [edit(1, 4, 1, 1, 'k')], [edit(1, 1, 1, 1, undefined)],
      ]) {
        t.call('edit', () => m.applyEdits(edits, true));
        t.call('edit without undo edits', () => m.applyEdits(edits));
        t.log('value', m.getValue(), m.getVersionId(), m.getAlternativeVersionId(), m.canUndo());
      }
      t.call('no range', () => m.applyEdits([{ text: 'x' }]));
      t.call('no text', () => m.applyEdits([{ range: range(1, 1, 1, 2) }]));
      t.log('value', m.getValue());
    },
  },
  {
    name: 'edits with history',
    run(t) {
      const { Selection } = t.api;
      const m = t.model('one\ntwo\nthree', 'css');
      t.watchModel(m, 'm');
      const push = (edits, before, computer) => t.call('push', () => m.pushEditOperations(before, edits, computer));
      const caret = [new Selection(1, 1, 1, 1)];
      push([edit(1, 1, 1, 1, 'x')], caret, (undo) => { t.log('undo edits', undo, m.getValue()); return [new Selection(1, 2, 1, 2)]; });
      push([edit(1, 2, 1, 2, 'y')], [new Selection(1, 2, 1, 2)], () => null);
      m.pushStackElement();
      push([edit(2, 1, 2, 4, 'A\nB', { identifier: { major: 1, minor: 2 } }), edit(1, 1, 1, 1, '-')], null, null);
      m.pushEOL(1);
      m.pushEOL(1);
      push([edit(1, 1, 1, 1, 'z')], caret, () => { throw new Error('from the computer'); });
      t.log('state', m.getValue(), m.getVersionId(), m.getAlternativeVersionId(), m.canUndo(), m.canRedo());
      for (const step of ['undo', 'undo', 'redo', 'undo', 'undo', 'undo', 'redo', 'redo', 'redo', 'redo', 'redo']) {
        t.call(step, () => m[step]());
        t.log('state', m.getValue(), m.getVersionId(), m.getAlternativeVersionId(), m.canUndo(), m.canRedo());
      }
      m.undo();
      m.popStackElement();
      push([edit(1, 1, 1, 1, 'w')], caret, () => null);
      t.log('state', m.canRedo(), m.getValue());
      m.undo();
      t.log('state', m.canRedo(), m.getValue());
      m.setValue('new');
      t.log('state', m.canUndo(), m.canRedo(), m.getVersionId());
      push([], null, null);
      t.log('state', m.canUndo());
      push([edit(1, 1, 1, 9, 'a'), edit(1, 2, 1, 3, 'b')], null, null);
      t.log('state', m.getValue(), m.canUndo());
    },
  },
  {
    name: 'set value and line ending',
    run(t) {
      const m = t.model('a\nb', 'css');
      t.watchModel(m, 'm');
      m.deltaDecorations([], [{ range: range(1, 1, 1, 2), options: { className: 'c' } }]);
      m.setEOL(1);
      m.setEOL(1);
      t.log('decorations', m.getAllDecorations(), m.canUndo());
      m.setValue('x\r\ny\nz');
      m.setValue('x\r\ny\nz');
      t.log('decorations', m.getAllDecorations(), m.getEOL());
      m.setValue('');
      t.log('eol', m.getEOL());
      t.call('null', () => m.setValue(null));
      t.call('undefined', () => m.setValue(undefined));
      m.setEOL(0);
      t.log('value', m.getValue(), m.getVersionId());
    },
  },
  {
    name: 'events in events',
    run(t) {
      const m = t.model('one two', 'css');
      let depth = 0;
      m.onDidChangeContent((e) => {
        t.log('first', e.versionId, m.getVersionId(), m.getValue());
        if (depth++ < 2) m.applyEdits([edit(1, 1, 1, 1, String(depth))]);
        t.log('first is done', e.versionId);
      });
      m.onDidChangeContent((e) => t.log('second', e.versionId, m.getValue(), e.changes));
      m.onDidChangeDecorations((e) => t.log('decorations', e));
      m.deltaDecorations([], [{ range: range(1, 1, 1, 4), options: { className: 'c' } }]);
      m.pushEditOperations(null, [edit(1, 1, 1, 1, 'x')], () => null);
      t.log('value', m.getValue());
      const undoing = m.onDidChangeContent((e) => {
        if (!e.isUndoing) return;
        t.log('nested', m.canUndo(), m.canRedo());
        m.undo();
        m.redo();
        t.log('nested', m.getValue());
      });
      m.pushStackElement();
      m.pushEditOperations(null, [edit(1, 1, 1, 1, 'y')], () => null);
      m.undo();
      undoing.dispose();
      m.redo();
      t.log('value', m.getValue());
    },
  },
  {
    name: 'decorations',
    async run(t) {
      const m = t.model(TEXT, 'plaintext');
      t.watchModel(m, 'm');
      const all = [
        { range: range(1, 1, 1, 4), options: { description: 'a', className: 'a b<c', hoverMessage: { value: 'h' }, stickiness: 1 } },
        { range: range(1, 5, 2, 2), options: { inlineClassName: 'i', isWholeLine: true, zIndex: 4, overviewRuler: { color: 'red', position: 4 } } },
        { range: range(3, 3, 3, 3), options: { glyphMarginClassName: 'g', glyphMargin: { position: 1 }, linesDecorationsClassName: 'l', linesDecorationsTooltip: '<"x">' } },
        { range: range(2, 1, 2, 2), options: { after: { content: 'after', inlineClassName: 'x', cursorStops: 1, attachedData: { x: 1 } }, before: { content: 'b', widthInEm: -1 } } },
        { range: range(4, 1, 4, 2), options: { minimap: { color: { id: 'x.y' }, position: 1, sectionHeaderText: 't' }, lineNumberClassName: 'n' } },
        { range: range(4, 1, 4, 2), options: { lineHeight: 900, marginClassName: 'm' } },
        { range: range(5, 1, 5, 1), options: { fontFamily: 'f', fontSize: '12px', blockClassName: 'bl', blockPadding: [1, 2, 3, 4] } },
        { range: range(9, 9, 1, 1), options: { className: 'squiggly-error', showIfCollapsed: true, overviewRuler: {} } },
        { range: range(7, 5, 7, 5), options: {} },
      ];
      const ids = t.call('add', () => m.deltaDecorations([], all, 3));
      const show = () => {
        for (const id of ids) t.log(id, m.getDecorationRange(id), m.getDecorationOptions(id));
        t.log('all', m.getAllDecorations());
        for (const args of [[3], [4], [0, true], [3, false, true]]) t.log(`all ${args}`, m.getAllDecorations(...args).map((d) => d.id));
        for (const name of [
          'getOverviewRulerDecorations', 'getInjectedTextDecorations', 'getAllMarginDecorations', 'getCustomLineHeightsDecorations',
        ]) t.log(name, m[name]().map((d) => d.id), m[name](4).map((d) => d.id));
        for (const line of [0, 1, 2, 4, 99]) t.log(`line ${line}`, m.getLineDecorations(line).map((d) => d.id));
        t.log('lines', m.getLinesDecorations(-1, 3).map((d) => d.id), m.getLinesDecorations(4, 99, 3, true).map((d) => d.id));
        t.log('range', m.getDecorationsInRange(range(1, 4, 3, 3)).map((d) => d.id),
          m.getDecorationsInRange(range(1, 1, 9, 9), 0, false, false, true).map((d) => d.id),
          m.getDecorationsInRange(range(1, 1, 9, 9), 0, false, false, false, true).map((d) => d.id));
      };
      show();
      m.applyEdits([edit(1, 2, 1, 2, 'NEW'), edit(1, 5, 1, 5, 'x\ny'), edit(4, 1, 4, 2, '', { forceMoveMarkers: true })]);
      show();
      t.call('replace', () => m.deltaDecorations([ids[0], 'none', ids[3]], [all[4]]));
      show();
      t.call('change', () => m.changeDecorations((accessor) => {
        const id = accessor.addDecoration(range(1, 1, 1, 2), { className: 'n' });
        accessor.changeDecoration(id, range(2, 1, 2, 2));
        accessor.changeDecorationOptions(id, { glyphMarginClassName: 'gg' });
        accessor.changeDecorationOptions('none', { className: 'x' });
        accessor.removeDecoration(ids[1]);
        t.log('inside', accessor.deltaDecorations([], []), accessor.deltaDecorations([ids[2]], [all[0], all[1]]));
        t.accessor = accessor;
        return id;
      }));
      t.call('late', () => t.accessor.addDecoration(range(1, 1, 1, 1), {}));
      t.call('throwing', () => m.changeDecorations(() => { throw new Error('in the callback'); }));
      show();
      t.call('nothing', () => [m.deltaDecorations([], []), m.deltaDecorations(null, [])]);
      t.log('missing', m.getDecorationRange('x'), m.getDecorationOptions(undefined));
      m.removeAllDecorationsWithOwnerId(3);
      t.log('all', m.getAllDecorations());
      const once = m.onDidChangeDecorations(() => { once.dispose(); m.deltaDecorations([], [all[0]]); });
      m.deltaDecorations([], [all[0]]);
      await t.settle(10);
    },
  },
  {
    name: 'bracket colors',
    async run(t) {
      const m = t.model('f([{(a)}]) )\n[(\n)] {', 'javascript');
      t.watchModel(m, 'm');
      t.log('all', m.getAllDecorations());
      t.log('range', m.getDecorationsInRange(range(1, 2, 1, 5)), m.getLineDecorations(2));
      m.applyEdits([edit(1, 1, 1, 1, '(')]);
      t.log('all', m.getAllDecorations().map((d) => [d.id, d.options.inlineClassName]));
      m.updateOptions({ bracketColorizationOptions: { enabled: true, independentColorPoolPerBracketType: true } });
      t.log('all', m.getAllDecorations().map((d) => [d.id, d.options.inlineClassName]));
      m.updateOptions({ bracketColorizationOptions: { enabled: false, independentColorPoolPerBracketType: true } });
      t.log('all', m.getAllDecorations());
    },
  },
  {
    name: 'words',
    async run(t) {
      for (const [language, text] of [
        ['javascript', 'let a_b = "it\'s x" + -12.5e3 + $foo.bar-baz; // don\'t\n  é😀 naïve'], ['css', '.a-b { color: #fff; --x-y: -1px }'],
        ['html', '<div class="a-b">it\'s</div><script>let a-b = 1</script>'], ['plaintext', 'don\'t a-b_c 1.5 x@y.z'], ['json', '{"a-b": -1.5}'],
        ['python', 'def a_b(self): return x-1'],
      ]) {
        const m = t.model(text, language);
        for (let line = 1; line <= m.getLineCount(); line++) {
          for (let column = 0; column <= m.getLineMaxColumn(line) + 1; column++) {
            const position = { lineNumber: line, column };
            t.log(`${language} ${line},${column}`, m.getWordAtPosition(position), m.getWordUntilPosition(position));
          }
        }
      }
    },
  },
  {
    name: 'markers without an editor',
    async run(t) {
      const { editor, MarkerSeverity } = t.api;
      const m = t.model(TEXT, 'plaintext', 'file:///marked');
      const n = t.model('x y', 'plaintext');
      t.watchService();
      t.watchModel(m, 'm');
      const marker = (severity, a, b, c, d, more) => ({ severity, message: 'msg', ...range(a, b, c, d), ...more });
      editor.setModelMarkers(m, 'one', [
        marker(MarkerSeverity.Error, 1, 1, 1, 9), marker(MarkerSeverity.Warning, 2, 2, 2, 2), marker(MarkerSeverity.Info, 3, 1, 3, Number.MAX_VALUE),
        marker(MarkerSeverity.Hint, 1, 3, 4, 1), marker(MarkerSeverity.Hint, 1, 3, 4, 1, { tags: [1] }), marker(MarkerSeverity.Hint, 7, 1, 7, 5, { tags: [2] }),
        marker(MarkerSeverity.Error, 1, 1, 1, 9, { message: '' }), marker(MarkerSeverity.Error, 0, -1, -5, 0, { code: { value: 'v', target: m.uri }, source: 's' }),
        marker(MarkerSeverity.Error, 7, 9, 7, 9), marker(MarkerSeverity.Warning, 6, 1, 6, 1, { tags: [1, 2] }),
      ]);
      editor.setModelMarkers(n, 'one', [marker(MarkerSeverity.Error, 1, 1, 1, 2)]);
      editor.setModelMarkers(m, 'two', [marker(MarkerSeverity.Info, 1, 1, 1, 2)]);
      t.log('now', editor.getModelMarkers({ resource: m.uri }));
      await t.settle();
      t.log('decorations', m.getAllDecorations());
      t.log('without', m.getAllDecorations(0, true), n.getAllDecorations());
      t.log('filters', editor.getModelMarkers({}).length, editor.getModelMarkers({ owner: 'one' }).length, editor.getModelMarkers({ owner: 'one', resource: m.uri, take: 2 }).length,
        editor.getModelMarkers({ take: 3 }).length, editor.getModelMarkers({ owner: 'none' }), editor.getModelMarkers({ owner: 'one', severities: 8 }).length);
      editor.setModelMarkers(m, 'one', []);
      editor.setModelMarkers(m, 'none', []);
      editor.setModelMarkers(null, 'one', []);
      await t.settle();
      t.log('decorations', m.getAllDecorations());
      editor.removeAllMarkers('two');
      await t.settle();
      n.dispose();
      t.log('left', editor.getModelMarkers({}));
      editor.setModelMarkers(m, 'one', [marker(MarkerSeverity.Error, 1, 1, 1, 9)]);
      m.dispose();
      t.log('left', editor.getModelMarkers({}));
      await t.settle();
      const again = t.model('other text', 'plaintext', 'file:///marked');
      t.log('again', again.getAllDecorations());
      editor.removeAllMarkers('one');
      await t.settle();
      t.log('again', again.getAllDecorations(), editor.getModelMarkers({}));
    },
  },
  {
    name: 'history of closed files',
    run(t) {
      const change = (m, text) => { m.pushStackElement(); m.pushEditOperations(null, [edit(1, 1, 1, 1, text)], () => null); };
      const state = (name, m) => t.log(name, m.getValue(), m.getVersionId(), m.getAlternativeVersionId(), m.canUndo(), m.canRedo());
      for (const uri of ['file:///f', 'inmemory://x/f', 'http://h/f', 'fake-fs:/f', 'vscode-remote://h/f', 'untitled:f']) {
        const open = (text) => t.model(text, 'css', uri);
        let m = open('text');
        change(m, 'a');
        change(m, 'b');
        change(m, 'c');
        m.undo();
        const text = m.getValue();
        m.dispose();
        t.log(`${uri} closed`, m.canUndo(), m.canRedo());
        m = open(text);
        state('same text', m);
        m.undo();
        m.redo();
        m.redo();
        state('redone', m);
        m.dispose();
        m = open('other');
        state('other text', m);
        change(m, 'd');
        const old = m;
        m.dispose();
        t.log('undo a closed file', old.canUndo(), old.undo(), old.canUndo(), old.canRedo());
        m = open('dother');
        state('after that', m);
        old.undo();
        change(m, 'e');
        t.log('through the old one', old.canUndo());
        old.undo();
        state('undone', m);
        m.dispose();
      }
    },
  },
  {
    name: 'editors and models',
    async run(t) {
      const { editor } = t.api;
      t.watchService();
      const a = t.model('one\ntwo', 'css', 'file:///a.css');
      t.watchModel(a, 'a');
      const own = t.editor({ value: 'own', language: 'javascript' });
      t.watchEditor(own, 'own');
      const ownModel = own.getModel();
      t.log('own', ownModel, own.getValue(), own.getId(), ownModel.isAttachedToEditor(), ownModel.getLanguageId());
      own.setModel(ownModel);
      own.setModel(a);
      t.log('now', own.getModel(), ownModel.isDisposed(), a.isAttachedToEditor(), own.getPosition(), own.getSelections());
      const none = t.editor({ model: null });
      t.watchEditor(none, 'none');
      t.log('none', none.getModel(), none.getValue(), none.getPosition(), none.getSelection(), none.getSelections(), none.hasModel(),
        none.executeEdits('x', []), none.pushUndoStop());
      none.setPosition({ lineNumber: 1, column: 1 });
      none.setValue('x');
      none.setModel(null);
      none.setModel(a);
      own.setModel(null);
      t.log('own', own.getModel(), a.isAttachedToEditor());
      none.setModel(null);
      t.log('a', a.isAttachedToEditor(), a.isDisposed());
      own.setModel(a);
      none.setModel(a);
      a.dispose();
      t.log('gone', own.getModel(), none.getModel());
      const b = t.model('b', 'css');
      const c = t.editor({ model: b, value: 'ignored', language: 'json' });
      t.watchEditor(c, 'c');
      t.log('c', c.getValue(), c.getModel() === b, b.getLanguageId());
      c.dispose();
      t.log('b', b.isDisposed(), b.isAttachedToEditor());
      const d = t.editor({});
      const left = d.getModel();
      t.watchModel(left, 'left');
      d.dispose();
      t.log('left', left.isDisposed(), editor.getModels());
      await t.settle();
    },
  },
  {
    name: 'an editor and its events',
    async run(t) {
      const { Selection, Range } = t.api;
      const e = t.editor({ value: 'one\ntwo\nthree', language: 'plaintext' });
      const m = e.getModel();
      await t.settle();
      t.watchEditor(e, 'e');
      t.watchModel(m, 'm');
      e.setPosition({ lineNumber: 2, column: 2 });
      e.setPosition({ lineNumber: 2, column: 2 });
      e.setPosition({ lineNumber: 99, column: 2 }, 'mine');
      e.setSelection(new Range(1, 2, 2, 1));
      e.setSelection(new Selection(2, 2, 1, 1));
      e.setSelections([new Selection(1, 1, 1, 2), new Selection(3, 1, 3, 1)], 'src', 3);
      t.call('bad', () => e.setPosition({}));
      t.call('bad', () => e.setSelections([]));
      t.log('execute', e.executeEdits('mine', [{ range: new Range(1, 1, 1, 1), text: 'x' }]));
      t.log('execute', e.executeEdits('mine', [{ range: new Range(3, 1, 3, 1), text: 'y\nz' }], [new Selection(1, 1, 2, 1)]));
      t.log('execute', e.executeEdits('mine', [{ range: new Range(1, 1, 1, 1), text: 'k' }], (undo) => { t.log('undo', undo); return [new Selection(1, 2, 1, 2)]; }));
      t.log('execute', e.executeEdits(null, [{ range: new Range(4, 1, 4, 1), text: 'q', forceMoveMarkers: true }]));
      m.applyEdits([edit(1, 1, 1, 1, '##')]);
      m.pushEditOperations(null, [edit(1, 1, 1, 1, '##\n')], () => null);
      m.undo();
      m.redo();
      e.trigger('src', 'undo');
      e.trigger('src', 'redo');
      e.setValue('new');
      m.setEOL(1);
      m.updateOptions({ tabSize: 3 });
      t.log('ids', e.deltaDecorations([], [{ range: new Range(1, 1, 1, 2), options: { className: 'x' } }]).length);
      t.api.editor.setModelLanguage(m, 'yaml');
      t.log('value', e.getValue({ lineEnding: '\n' }), e.getValue({ preserveBOM: true }), e.getSelections());
      await t.settle();
      e.updateOptions({ readOnly: true });
      t.log('read-only', e.executeEdits('x', [{ range: new Range(1, 1, 1, 1), text: 'x' }]), e.pushUndoStop(), e.popUndoStop());
      e.trigger('src', 'undo');
      m.applyEdits([edit(1, 1, 1, 1, 'still')]);
      t.log('value', e.getValue());
      e.updateOptions({ readOnly: false });
    },
  },
  {
    name: 'commands in an editor',
    async run(t) {
      const { Selection } = t.api;
      const e = t.editor({ value: 'one (two)\nthree', language: 'javascript' });
      await t.settle();
      t.watchEditor(e, 'e');
      e.setSelection(new Selection(1, 2, 1, 2));
      for (const [id, payload] of [
        ['type', { text: 'x' }], ['type', { text: '(' }], ['type', { text: ')' }], ['type', { text: '\n' }], ['cursorLeft'], ['cursorRight'], ['cursorDown'],
        ['cursorHome'], ['cursorEnd'], ['deleteLeft'], ['deleteRight'], ['paste', { text: 'p1\np2' }], ['cut'], ['undo'], ['undo'], ['redo'],
        ['editor.action.selectAll'], ['type', { text: 'z' }], ['compositionType', { text: 'q', replacePrevCharCnt: 1, replaceNextCharCnt: 0, positionDelta: 0 }],
      ]) {
        t.log(id);
        e.trigger('src', id, payload);
      }
      t.log('value', e.getValue(), e.getSelections());
    },
  },
  {
    name: 'editors on one model',
    async run(t) {
      const { Selection } = t.api;
      const m = t.model('one\ntwo\nthree\nfour', 'plaintext');
      t.watchModel(m, 'm');
      const a = t.editor({ model: m });
      const b = t.editor({ model: m });
      await t.settle();
      t.watchEditor(a, 'a');
      t.watchEditor(b, 'b');
      a.setSelection(new Selection(1, 2, 1, 2));
      b.setSelections([new Selection(1, 4, 2, 2), new Selection(4, 3, 4, 1)]);
      a.trigger('keyboard', 'type', { text: 'X' });
      a.trigger('keyboard', 'type', { text: '\n' });
      b.trigger('keyboard', 'type', { text: '!' });
      t.log('selections', a.getSelections(), b.getSelections());
      a.trigger('keyboard', 'undo');
      b.trigger('keyboard', 'undo');
      m.redo();
      t.log('selections', a.getSelections(), b.getSelections());
      a.deltaDecorations([], [{ range: range(1, 1, 1, 2), options: { className: 'of-a', lineHeight: 30 } }]);
      b.deltaDecorations([], [{ range: range(1, 1, 1, 2), options: { className: 'of-b' } }]);
      t.log('for a', a.getLineDecorations(1).map((d) => d.options.className), b.getDecorationsInRange(range(1, 1, 1, 9)).map((d) => d.options.className));
      b.executeEdits('mine', [{ range: range(1, 1, 2, 1), text: '' }], [new Selection(2, 1, 2, 2)]);
      t.log('selections', a.getSelections(), b.getSelections(), m.getValue());
      // With the focus, Monaco's word highlighter works after a change of the model even when it is off.
      document.activeElement.blur();
      a.setModel(t.model('else'));
      t.log('left', m.getAllDecorations().filter((d) => d.options.className).map((d) => d.options.className));
      b.trigger('keyboard', 'deleteLeft');
      t.log('b', b.getSelections(), a.getSelections());
      m.setValue('new text');
      t.log('b', b.getSelections());
      await t.settle();
    },
  },
  {
    name: 'cancellation, keys and tokens',
    async run(t) {
      const { CancellationTokenSource, KeyCode, KeyMod, Token } = t.api;
      t.log('keys', KeyMod.chord(KeyMod.CtrlCmd | KeyCode.KeyK, KeyMod.Shift | KeyMod.Alt | KeyMod.WinCtrl | KeyCode.F1), KeyMod.chord(1));
      const token = new Token(3, 'comment', 'css');
      t.log('token', `${token}`, token.offset, token.type, token.language);
      const watch = (source, name) => source.token.onCancellationRequested((e) => t.log(name, e));
      const parent = new CancellationTokenSource();
      const child = new CancellationTokenSource(parent.token);
      watch(parent, 'parent');
      watch(child, 'child').dispose();
      watch(child, 'child 2');
      parent.cancel();
      parent.cancel();
      t.log('state', parent.token.isCancellationRequested, child.token.isCancellationRequested);
      watch(child, 'late');
      watch(child, 'never').dispose();
      const early = new CancellationTokenSource();
      early.cancel();
      watch(early, 'early');
      const ended = new CancellationTokenSource();
      ended.dispose();
      watch(ended, 'ended');
      ended.cancel();
      const both = new CancellationTokenSource();
      watch(both, 'both');
      both.dispose(true);
      t.log('state', early.token.isCancellationRequested, ended.token.isCancellationRequested, both.token.isCancellationRequested);
      await t.settle();
    },
  },
  {
    name: 'selection highlights',
    async run(t) {
      const { Selection } = t.api;
      const e = t.editor({ value: 'ab ab\nab x ab', occurrencesHighlight: 'singleFile' });
      const m = e.getModel();
      const marks = () => t.log('marks', m.getAllDecorations().filter((d) => d.options.className === 'selectionHighlight')
        .map(({ range: r, options, ownerId }) => ({ r, options, ownerId })));
      e.setSelection(new Selection(1, 1, 1, 3));
      marks();
      await t.settle();
      e.setSelection(new Selection(2, 1, 2, 3));
      marks();
      e.updateOptions({ occurrencesHighlight: 'off' });
      e.setSelection(new Selection(2, 6, 2, 8));
      marks();
      e.setPosition({ lineNumber: 1, column: 1 });
      marks();
    },
  },
  {
    name: 'markers with an editor',
    async run(t) {
      const { editor, MarkerSeverity } = t.api;
      const e = t.editor({ value: 'let a = 1;\nlet b;', language: 'plaintext' });
      const m = e.getModel();
      await t.settle();
      t.watchService();
      t.watchModel(m, 'm');
      editor.setModelMarkers(m, 'o', [{ severity: MarkerSeverity.Error, message: 'x', ...range(1, 5, 1, 5) }, { severity: MarkerSeverity.Hint, message: 'x', ...range(2, 1, 2, 9) }]);
      await t.settle();
      t.log('decorations', m.getAllDecorations().filter((d) => d.options.className).map(({ range: r, options, ownerId }) => ({ r, options, ownerId })));
      m.applyEdits([edit(1, 1, 1, 1, '  ')]);
      t.log('moved', m.getAllDecorations().filter((d) => d.options.className).map((d) => d.range), editor.getModelMarkers({}));
      e.setModel(null);
      await t.settle();
      t.log('gone', editor.getModelMarkers({}));
    },
  },
  ...[
    [{ tabSize: 2 }, { insertSpaces: false }], [{ detectIndentation: false, tabSize: 3 }, { detectIndentation: true }], [{ fontSize: 20 }, { fontSize: 14 }],
    [{ trimAutoWhitespace: false, indentSize: 5 }, { indentSize: 'tabSize' }], [{ bracketPairColorization: { enabled: false } }, { 'bracketPairColorization.enabled': false }],
    [{ insertSpaces: 'false', tabSize: '6' }, { tabSize: 0 }], [{ tabSize: 1000, largeFileOptimizations: false }, { tabSize: undefined }],
  ].map((list) => ({
    name: `settings for all models: ${JSON.stringify(list)}`,
    async run(t) {
      const { editor } = t.api;
      const models = {
        tabs: t.model('\ta\n\t\tb\n\tc'), spaces: t.model('  a\n    b\n  c', 'css', 'file:///spaces.css'), none: t.model('x', 'javascript'),
        yaml: t.model('x', 'yaml'), go: t.model('x', 'go'), brackets: t.model('(())', 'javascript'),
      };
      const all = () => { for (const [name, m] of Object.entries(models)) t.log(name, m.getOptions()); };
      all();
      for (const [name, m] of Object.entries(models)) t.watchModel(m, name);
      const e = t.editor({ value: '(x)', language: 'javascript', ...list[0] });
      t.log('own', e.getModel().getOptions());
      all();
      models.none.updateOptions({ tabSize: 7 });
      e.updateOptions(list[1]);
      t.log('own', e.getModel().getOptions());
      all();
      e.updateOptions(list[1]);
      e.dispose();
      models.new = t.model('new', 'yaml', 'file:///new.yaml');
      all();
      editor.setModelLanguage(models.new, 'css');
      t.log('new', models.new.getOptions());
      // Back to the defaults for the next case.
      t.editor({
        model: null, tabSize: 4, insertSpaces: true, detectIndentation: true, trimAutoWhitespace: true, indentSize: 'tabSize', fontSize: 14,
        largeFileOptimizations: true, 'bracketPairColorization.enabled': true,
      });
      all();
    },
  })),
  {
    name: 'history that does not fit the text',
    async run(t) {
      const m = t.model('abcd', 'plaintext');
      const e = t.editor({ model: m, ...QUIET });
      await t.settle();
      t.watchModel(m, 'm');
      t.watchEditor(e, 'e');
      for (const undo of [() => m.undo(), () => e.trigger('keyboard', 'undo')]) {
        m.setValue('abcd');
        m.pushEditOperations([], [{ range: range(1, 1, 1, 2), text: 'x' }, { range: range(1, 2, 1, 3), text: 'y' }], () => null);
        m.applyEdits([{ range: range(1, 1, 1, 5), text: '😀' }]);
        t.call('undo', undo);
        t.log('state', m.getValue(), m.canUndo(), m.canRedo(), m.getVersionId(), m.getAlternativeVersionId());
        await t.settle();
      }
    },
  },
  {
    name: 'a new text after text from a decoration',
    async run(t) {
      const m = t.model('a\nb\n', 'javascript');
      const e = t.editor({ model: m, ...QUIET });
      await t.settle();
      m.getAllDecorations();
      t.watchModel(m, 'm');
      t.watchEditor(e, 'e');
      m.setValue('(a)\nb\n{}');
      await t.settle();
      e.setModel(null);
      e.setModel(m);
      await t.settle();
      m.deltaDecorations([], [{ range: range(1, 1, 2, 1), options: { after: { content: 'x' } } }]);
      m.setValue('{\n(a)\n}\n');
      await t.settle();
    },
  },
  {
    name: 'how far the view scrolls to show something',
    async run(t) {
      const { Selection } = t.api;
      const text = Array.from({ length: 100 }, (_, i) => `line ${i}`).join('\n');
      const settings = [
        {},
        { scrollBeyondLastLine: false, stickyScroll: { enabled: false } },
        { stickyScroll: { maxLineCount: 2 }, cursorSurroundingLines: 3 },
        { cursorSurroundingLines: 40, cursorSurroundingLinesStyle: 'all' },
      ];
      for (const options of settings) {
        const e = t.editor({ model: t.model(text), lineHeight: 20, ...QUIET, ...options });
        await t.settle();
        const steps = [
          ...['revealLine', 'revealLineInCenter', 'revealLineInCenterIfOutsideViewport', 'revealLineNearTop'].flatMap((name) => (
            [50, 52, 40, 1, 100, 95, 60].map((line) => [name, line]))),
          ...['revealPosition', 'revealPositionInCenter', 'revealPositionInCenterIfOutsideViewport', 'revealPositionNearTop']
            .flatMap((name) => [30, 31, 99, 2].map((lineNumber) => [name, { lineNumber, column: 3 }])),
          ['setScrollTop', 5000], ['setScrollTop', 333], ['setScrollTop', -5],
        ];
        for (const [name, argument] of steps) {
          e[name](argument);
          t.log(name, argument, e.getScrollTop());
        }
        e.focus();
        const cursors = [[[50, 1]], [[1, 1], [4, 2]], [[1, 1], [90, 1]], [[70, 3]]];
        for (const positions of cursors) {
          e.setSelections(positions.map(([line, column]) => new Selection(line, column, line, column)));
          t.log('selections', e.getScrollTop());
          for (const command of ['cursorDown', 'cursorUp', 'type', 'undo', 'redo', 'cursorTop', 'undo', 'cursorBottom', 'deleteLeft']) {
            e.trigger('keyboard', command, { text: 'x' });
            t.log(command, e.getScrollTop());
          }
          e.setScrollTop(400);
          e.trigger('keyboard', 'editor.action.selectAll');
          t.log('select all', e.getScrollTop());
          e.executeEdits('x', [{ range: range(1, 1, 1, 1), text: 'x' }]);
          t.log('edits', e.getScrollTop());
        }
      }
    },
  },
  // The later ones have found differences.
  ...[...Array.from({ length: COUNT }, (_, i) => i + SEED), ...(parameters.has('seed') ? [] : HARD_SEEDS)].map((seed) => ({
    name: `random ${seed}`,
    async run(t) {
      const { Selection } = t.api;
      const { int, pick } = random(seed * 7919 + 1);
      const languages = ['plaintext', 'css', 'javascript', 'python'];
      const texts = ['', 'one\ntwo\nthree', '{\n\t(a)\n}\n', 'a\r\nb\r\n', '  if x:\n    y\n', 'é😀\nx'];
      const models = [t.model(pick(texts), pick(languages)), t.model(pick(texts), pick(languages), `file:///random${seed}.css`)];
      const editors = seed % 3 ? [t.editor({ model: models[0], ...QUIET }), t.editor({ model: pick(models), ...QUIET })] : [];
      await t.settle();
      models.forEach((m, i) => t.watchModel(m, `m${i}`));
      editors.forEach((e, i) => t.watchEditor(e, `e${i}`));
      const line = () => int(5);
      const someRange = () => { const [a, b] = [line(), line()]; return range(Math.min(a, b), int(6), Math.max(a, b), int(6)); };
      const text = () => pick(['x', '', '(', ')', 'ab\ncd', '\n', '\r\n', '  ', null, '{}', 'é', '😀']);
      const someEdits = () => {
        const first = someRange();
        const edits = [{ range: first, text: text(), forceMoveMarkers: int(3) === 0 }];
        if (int(3) === 0) edits.push({ range: range(first.endLineNumber + 1, 1, first.endLineNumber + 1, 1 + int(3)), text: text() });
        return int(2) ? edits : edits.reverse();
      };
      const someSelection = () => new Selection(line(), int(6), line(), int(6));
      const ids = [];
      for (let i = 0; i < 40; i++) {
        const m = pick(models);
        const e = editors.length ? pick(editors) : null;
        const step = int(e ? 22 : 13);
        t.log(`step ${i}: ${step}`);
        t.call('do', () => {
          switch (step) {
            case 0: case 1: return m.applyEdits(someEdits(), int(2) === 0);
            case 2: case 3: return m.pushEditOperations([someSelection()], someEdits(), () => (int(2) ? [someSelection()] : null));
            case 4: return m.undo();
            case 5: return m.redo();
            case 6: return m.pushStackElement();
            case 7: return int(2) ? m.setEOL(int(2)) : m.pushEOL(int(2));
            case 8: return int(4) ? m.updateOptions({ tabSize: 1 + int(8) }) : m.setValue(pick(texts));
            case 9: {
              const options = pick([{ className: 'c' }, { minimap: { color: 'red', position: 1 } }, { after: { content: 'x' } }, { stickiness: int(4), overviewRuler: { color: 'b' } }]);
              ids.push(...m.deltaDecorations(int(2) && ids.length ? [pick(ids)] : [], [{ range: someRange(), options }]));
              return undefined;
            }
            case 10: return m.getWordAtPosition({ lineNumber: 1 + int(3), column: 1 + int(5) });
            case 11: return m.findMatches(pick(['x', 'a', '\\w+', '\n']), int(2) ? someRange() : false, int(2) === 0, false, null, true);
            case 12: return t.api.editor.setModelLanguage(m, pick(languages));
            case 13: return e.setSelection(someSelection());
            case 14: return e.setSelections([someSelection(), someSelection()], 'many');
            case 15: case 16: return e.trigger('keyboard', 'type', { text: pick(['x', '(', ')', '\n', '"', ' ']) });
            case 17: return e.trigger('keyboard', pick(['undo', 'redo']));
            case 18: return e.trigger('keyboard', pick(['cursorLeft', 'cursorDown', 'cursorEnd', 'deleteLeft', 'deleteRight']));
            case 19: return e.executeEdits('some', someEdits(), int(2) ? [someSelection()] : undefined);
            // See 'editors on one model' for the focus.
            case 20: document.activeElement.blur(); return e.setModel(pick([...models, null]));
            default: return e.trigger('keyboard', 'paste', { text: pick(['p', 'p\nq', 'line\n']) });
          }
        });
        t.log('state', models.map((x) => [x.getValue(), x.getVersionId(), x.getAlternativeVersionId(), x.canUndo(), x.canRedo(), x.getOptions().originalIndentSize, x.getLanguageId()]), editors.map((x) => x.getSelections()));
        if (i % 8 === 7) await t.settle();
        t.log('decorations', models.map((x) => x.getAllDecorations().filter((d) => Object.values(d.options).some((v) => typeof v === 'string' && v !== d.options.description))
          .map((d) => [d.range, d.options.className, d.options.inlineClassName])));
      }
    },
  })),
];
