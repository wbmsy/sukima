/** Shows a theme (Settings → 見た目): `data-theme` on <html>. Also kept in
 * localStorage so the next start shows it before Rust answers. */
const KEY = "sukima-theme";

export function applyTheme(id: string) {
  document.documentElement.dataset.theme = id;
  try {
    localStorage.setItem(KEY, id);
  } catch {
    // Storage may be off; the theme still comes from Rust a moment later.
  }
}

/** The theme shown last time (or standard), at once. */
export function applySavedTheme() {
  let id = "standard";
  try {
    id = localStorage.getItem(KEY) ?? id;
  } catch {
    // As above.
  }
  document.documentElement.dataset.theme = id;
}
