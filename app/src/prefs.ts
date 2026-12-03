// Preferências da interface (localStorage) + favoritos e histórico.
import type { SearchOptions, SortField } from "./api";

export interface Prefs {
  theme: "system" | "dark" | "light";
  density: "compact" | "normal" | "comfortable";
  hotkey: string;
  closeToTray: boolean;
  escHides: boolean;
  showPreview: boolean;
  /** Busca o texto digitado dentro dos arquivos (content:). */
  searchContent: boolean;
  previewWidth: number;
  showCreated: boolean;
  options: SearchOptions;
  sort: SortField;
  descending: boolean;
  widths: Record<string, number>;
}

export interface SavedSearch {
  name: string;
  query: string;
  chip: string;
  date: string;
  size: string;
  searchContent?: boolean;
}

const DEFAULTS: Prefs = {
  theme: "system",
  density: "normal",
  hotkey: "Ctrl+Alt+Space",
  closeToTray: true,
  escHides: true,
  showPreview: true,
  searchContent: false,
  previewWidth: 300,
  showCreated: false,
  options: { match_case: false, whole_word: false, match_path: false, regex: false },
  sort: "name",
  descending: false,
  widths: {},
};

function load<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw ? { ...fallback, ...JSON.parse(raw) } : fallback;
  } catch {
    return fallback;
  }
}

export const prefs: Prefs = load("bu.prefs", DEFAULTS);

export function savePrefs(): void {
  localStorage.setItem("bu.prefs", JSON.stringify(prefs));
}

function loadList<T>(key: string): T[] {
  try {
    const v = JSON.parse(localStorage.getItem(key) ?? "[]");
    return Array.isArray(v) ? v : [];
  } catch {
    return [];
  }
}

export const favorites = {
  list: (): SavedSearch[] => loadList<SavedSearch>("bu.favorites"),
  add(s: SavedSearch) {
    const all = this.list().filter((f) => f.name !== s.name);
    all.unshift(s);
    localStorage.setItem("bu.favorites", JSON.stringify(all.slice(0, 50)));
  },
  remove(name: string) {
    localStorage.setItem("bu.favorites", JSON.stringify(this.list().filter((f) => f.name !== name)));
  },
};

export const history = {
  list: (): string[] => loadList<string>("bu.history"),
  push(q: string) {
    const t = q.trim();
    if (t.length < 2) return;
    const all = this.list().filter((h) => h !== t && !t.startsWith(h));
    all.unshift(t);
    localStorage.setItem("bu.history", JSON.stringify(all.slice(0, 20)));
  },
  clear() {
    localStorage.removeItem("bu.history");
  },
};

export function applyTheme(): void {
  const dark = prefs.theme === "dark" || (prefs.theme === "system" && matchMedia("(prefers-color-scheme: dark)").matches);
  document.documentElement.dataset.theme = dark ? "dark" : "light";
  document.documentElement.dataset.density = prefs.density;
}
