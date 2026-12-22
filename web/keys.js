// The numbers of keys and key combinations (`keyCodes.js` and `editorBaseApi.js` of monaco-editor 0.58.0).

// In the order of their numbers, from -1.
const NAMES = `
  DependsOnKbLayout Unknown Backspace Tab Enter Shift Ctrl Alt PauseBreak CapsLock Escape Space PageUp PageDown
  End Home LeftArrow UpArrow RightArrow DownArrow Insert Delete Digit0 Digit1 Digit2 Digit3 Digit4 Digit5 Digit6
  Digit7 Digit8 Digit9 KeyA KeyB KeyC KeyD KeyE KeyF KeyG KeyH KeyI KeyJ KeyK KeyL KeyM KeyN KeyO KeyP KeyQ KeyR
  KeyS KeyT KeyU KeyV KeyW KeyX KeyY KeyZ Meta ContextMenu F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 F11 F12 F13 F14 F15 F16
  F17 F18 F19 F20 F21 F22 F23 F24 NumLock ScrollLock Semicolon Equal Comma Minus Period Slash Backquote
  BracketLeft Backslash BracketRight Quote OEM_8 IntlBackslash Numpad0 Numpad1 Numpad2 Numpad3 Numpad4 Numpad5
  Numpad6 Numpad7 Numpad8 Numpad9 NumpadMultiply NumpadAdd NUMPAD_SEPARATOR NumpadSubtract NumpadDecimal
  NumpadDivide KEY_IN_COMPOSITION ABNT_C1 ABNT_C2 AudioVolumeMute AudioVolumeUp AudioVolumeDown BrowserSearch
  BrowserHome BrowserBack BrowserForward MediaTrackNext MediaTrackPrevious MediaStop MediaPlayPause
  LaunchMediaPlayer LaunchMail LaunchApp2 Clear MAX_VALUE
`.trim().split(/\s+/);

export const KeyCode = {};
NAMES.forEach((name, i) => {
  KeyCode[name] = i - 1;
  KeyCode[i - 1] = name;
});

export class KeyMod {
  static CtrlCmd = 2048;
  static Shift = 1024;
  static Alt = 512;
  static WinCtrl = 256;

  static chord(firstPart, secondPart) {
    const chordPart = ((secondPart & 0x0000FFFF) << 16) >>> 0;
    return (firstPart | chordPart) >>> 0;
  }
}
