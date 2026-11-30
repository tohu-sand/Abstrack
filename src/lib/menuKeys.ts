// The keys of the menu bar's items, matched by the window. On Windows the
// menu sees no key typed while the web view has the keyboard, which is
// nearly always; the application lists the keys where that is so. A key
// does what choosing its item does, if the item can be chosen, and the page
// and the fields under it do not see the key, as with the menu's own keys.

import * as api from "./backend";

interface Host {
  /** Resolves once the application has the text of the comment fields closed so far. */
  written: () => Promise<void>;
  error: (text: string) => void;
}

// Keys a text field acts on itself: undo, redo, copy, and going to either
// end of its text.
const FIELD_KEYS = new Set(["Ctrl+Z", "Ctrl+Shift+Z", "Ctrl+C", "Ctrl+Home", "Ctrl+End"]);

const MODIFIERS = ["Ctrl", "Shift", "Alt"];

// By the Windows virtual-key code, which `keyCode` carries and the menu
// matches keys by. `key` changes with Shift and the keyboard layout: the
// menu's Ctrl+Shift+Equal is the key with "+" on it, which on a Japanese
// keyboard is not the key with "=".
const NAMED: Record<number, string> = { 33: "PageUp", 34: "PageDown", 35: "End", 36: "Home", 187: "Equal", 189: "Minus" };

function keyName(code: number): string | undefined {
  if ((code >= 48 && code <= 57) || (code >= 65 && code <= 90)) return String.fromCharCode(code);
  if (code >= 112 && code <= 135) return `F${code - 111}`;
  return NAMED[code];
}

/** "CmdOrCtrl+Shift+S" as `pressed` writes it: "Ctrl+Shift+S". */
function normalize(keys: string): string {
  const parts = keys.split("+");
  const name = parts.pop() ?? "";
  const modifiers = parts.map((m) => (m === "CmdOrCtrl" ? "Ctrl" : m));
  return [...MODIFIERS.filter((m) => modifiers.includes(m)), ...modifiers.filter((m) => !MODIFIERS.includes(m)), name].join("+");
}

function pressed(e: KeyboardEvent): string | undefined {
  const name = keyName(e.keyCode);
  if (!name || e.metaKey) return undefined;
  return [e.ctrlKey && "Ctrl", e.shiftKey && "Shift", e.altKey && "Alt", name].filter(Boolean).join("+");
}

export class MenuKeys {
  /** Item ids by key. */
  private items = new Map<string, string>();

  constructor(private host: Host) {}

  async load(): Promise<void> {
    try {
      for (const s of await api.menuShortcuts()) this.items.set(normalize(s.keys), s.id);
    } catch (e) {
      this.host.error(`ショートカットを読み込めませんでした: ${String(e)}`);
    }
  }

  /** For the window, ahead of the page and the fields. */
  keyDown = (e: KeyboardEvent): void => {
    if (e.isComposing) return;
    const keys = pressed(e);
    const id = keys && this.items.get(keys);
    if (!keys || !id) return;
    const active = document.activeElement;
    if ((active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement) && FIELD_KEYS.has(keys)) return;
    e.preventDefault();
    e.stopPropagation();
    void this.choose(id, active instanceof HTMLTextAreaElement ? active : null);
  };

  /**
   * A comment being typed is kept first: until then the document does not
   * have its text, and saving finds nothing to save.
   */
  private async choose(id: string, typing: HTMLTextAreaElement | null): Promise<void> {
    if (typing) {
      typing.blur();
      await this.host.written();
    }
    try {
      await api.chooseMenuItem(id);
    } catch (e) {
      this.host.error(`ショートカットを実行できませんでした: ${String(e)}`);
    }
  }
}
