/** "元に戻す" right after a deletion: App shows the offer for a few seconds;
 * restoring brings the record back through Rust (`*_restore`). */
export type UndoOffer = { message: string; restore: () => Promise<unknown> };

const SHOWN_MS = 7000;

export const undo = $state<{ offer: UndoOffer | null }>({ offer: null });
let timer: ReturnType<typeof setTimeout> | undefined;

export function offerUndo(message: string, restore: () => Promise<unknown>) {
  undo.offer = { message, restore };
  clearTimeout(timer);
  timer = setTimeout(() => (undo.offer = null), SHOWN_MS);
}

export function dismissUndo() {
  clearTimeout(timer);
  undo.offer = null;
}
