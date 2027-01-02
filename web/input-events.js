// Standard keyboard/mouse event payloads (`base/browser/keyboardEvent.js`
// and `mouseEvent.js`, `editor/browser/editorDom.js` of monaco-editor
// 0.58.0): the shapes behind `IKeyboardEvent`, `IMouseEvent` and
// `IEditorMouseEvent`.

const IS_MAC = /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
const IS_FIREFOX = navigator.userAgent.includes('Firefox');
const IS_LINUX = navigator.userAgent.includes('Linux');

// Monaco's EVENT_KEY_CODE_MAP: browser keyCode -> KeyCode.
const EVENT_KEY_CODE_MAP = {"8":1,"9":2,"12":131,"13":3,"16":4,"17":5,"18":6,"19":7,"20":8,"27":9,"32":10,"33":11,"34":12,"35":13,"36":14,"37":15,"38":16,"39":17,"40":18,"45":19,"46":20,"48":21,"49":22,"50":23,"51":24,"52":25,"53":26,"54":27,"55":28,"56":29,"57":30,"65":31,"66":32,"67":33,"68":34,"69":35,"70":36,"71":37,"72":38,"73":39,"74":40,"75":41,"76":42,"77":43,"78":44,"79":45,"80":46,"81":47,"82":48,"83":49,"84":50,"85":51,"86":52,"87":53,"88":54,"89":55,"90":56,"91":57,"93":58,"96":98,"97":99,"98":100,"99":101,"100":102,"101":103,"102":104,"103":105,"104":106,"105":107,"106":108,"107":109,"108":110,"109":111,"110":112,"111":113,"112":59,"113":60,"114":61,"115":62,"116":63,"117":64,"118":65,"119":66,"120":67,"121":68,"122":69,"123":70,"124":71,"125":72,"126":73,"127":74,"128":75,"129":76,"130":77,"131":78,"132":79,"133":80,"134":81,"135":82,"144":83,"145":84,"166":122,"167":123,"170":120,"172":121,"173":117,"174":119,"175":118,"176":124,"177":125,"178":126,"179":127,"180":129,"181":128,"183":130,"186":85,"187":86,"188":87,"189":88,"190":89,"191":90,"192":91,"193":115,"194":116,"219":92,"220":93,"221":94,"222":95,"223":96,"226":97,"229":114};

const MODIFIER_KEY_CODES = new Set([4, 5, 6, 57]); // Shift, Ctrl, Alt, Meta

export function extractKeyCode(e) {
  if (e.charCode) {
    const char = String.fromCharCode(e.charCode).toUpperCase();
    return /^[A-Z]$/.test(char) ? 31 + char.charCodeAt(0) - 65 : 0;
  }
  const keyCode = e.keyCode;
  if (keyCode === 3) return 7; // PauseBreak
  if (IS_FIREFOX) {
    switch (keyCode) {
      case 59: return 85; // Semicolon
      case 60: if (IS_LINUX) return 97; break; // IntlBackslash
      case 61: return 86; // Equal
      case 107: return 109; // NumpadAdd
      case 109: return 111; // NumpadSubtract
      case 173: return 88; // Minus
      case 224: if (IS_MAC) return 57; break; // Meta
      default: break;
    }
  } else if (IS_MAC && keyCode === 93) {
    return 57;
  } else if (!IS_MAC && keyCode === 92) {
    return 57;
  }
  return EVENT_KEY_CODE_MAP[keyCode] || 0;
}

const CTRL_KEY_MOD = IS_MAC ? 256 : 2048;
const META_KEY_MOD = IS_MAC ? 2048 : 256;

/** Monaco's `StandardKeyboardEvent` (`IKeyboardEvent`). */
export class StandardKeyboardEvent {
  constructor(source) {
    this._standardKeyboardEventBrand = true;
    const e = source;
    this.browserEvent = e;
    this.target = e.target;
    this.ctrlKey = e.ctrlKey;
    this.shiftKey = e.shiftKey;
    this.altKey = e.altKey;
    this.metaKey = e.metaKey;
    this.altGraphKey = e.getModifierState?.('AltGraph');
    this.code = e.code;
    this.keyCode = e.isComposing ? 114 : extractKeyCode(e);
    this.ctrlKey = this.ctrlKey || this.keyCode === 5;
    this.altKey = this.altKey || this.keyCode === 6;
    this.shiftKey = this.shiftKey || this.keyCode === 4;
    this.metaKey = this.metaKey || this.keyCode === 57;
    this._asKeybinding = this._computeKeybinding();
    this._asKeyCodeChord = {
      ctrlKey: this.ctrlKey, shiftKey: this.shiftKey,
      altKey: this.altKey, metaKey: this.metaKey,
      keyCode: MODIFIER_KEY_CODES.has(this.keyCode) ? 0 : this.keyCode,
    };
  }

  preventDefault() { this.browserEvent?.preventDefault?.(); }
  stopPropagation() { this.browserEvent?.stopPropagation?.(); }
  toKeyCodeChord() { return this._asKeyCodeChord; }
  equals(other) { return this._asKeybinding === other; }

  _computeKeybinding() {
    let result = 0;
    if (this.ctrlKey) result |= CTRL_KEY_MOD;
    if (this.altKey) result |= 512;
    if (this.shiftKey) result |= 1024;
    if (this.metaKey) result |= META_KEY_MOD;
    if (!MODIFIER_KEY_CODES.has(this.keyCode)) result |= this.keyCode;
    return result;
  }
}

/** Monaco's `EditorMouseEvent` (`IMouseEvent`). */
export class EditorMouseEvent {
  constructor(e, editorViewDomNode) {
    this.timestamp = Date.now();
    this.browserEvent = e;
    this.leftButton = e.button === 0;
    this.middleButton = e.button === 1;
    this.rightButton = e.button === 2;
    this.buttons = e.buttons;
    this.defaultPrevented = e.defaultPrevented;
    this.target = e.target;
    this.detail = e.detail || 1;
    if (e.type === 'dblclick') this.detail = 2;
    this.ctrlKey = e.ctrlKey;
    this.shiftKey = e.shiftKey;
    this.altKey = e.altKey;
    this.metaKey = e.metaKey;
    this.posx = e.pageX;
    this.posy = e.pageY;
    this._editorMouseEventBrand = undefined;
    this.isFromPointerCapture = false;
    this.pos = { x: this.posx, y: this.posy };
    this._editorViewDomNode = editorViewDomNode;
  }

  get editorPos() {
    if (!this._editorPos) {
      const rect = this._editorViewDomNode.getBoundingClientRect();
      this._editorPos = {
        x: rect.left + window.scrollX, y: rect.top + window.scrollY,
      };
    }
    return this._editorPos;
  }

  get relativePos() {
    if (!this._relativePos) {
      const pos = this.editorPos;
      this._relativePos = { x: this.posx - pos.x, y: this.posy - pos.y };
    }
    return this._relativePos;
  }

  preventDefault() { this.browserEvent.preventDefault(); }
  stopPropagation() { this.browserEvent.stopPropagation(); }
}
