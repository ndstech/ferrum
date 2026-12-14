/**
 * FER-602: mouse side buttons navigate the history of the pane under the pointer.
 * Button 3 (XButton1) = Back, button 4 (XButton2) = Forward. WebView2's own browser
 * history jump is always suppressed; navigation itself is skipped while a modal is open
 * (the image viewer handles buttons 3/4 itself) and when the pointer is not over a pane.
 */
import { getPane } from './stores/panesRegistry.svelte';
import { dialogs } from './stores/dialogStore.svelte';
import { imageViewer } from './stores/imageViewerStore.svelte';
import { modalDepth } from './dialogKit';
import { ui, type PaneId } from './uiState.svelte';

export function isSideButton(e: { button: number }): boolean {
  return e.button === 3 || e.button === 4;
}

/** Pane id of the `[data-pane]` ancestor of `target`, or undefined. */
export function paneIdFromTarget(target: EventTarget | null): PaneId | undefined {
  const el = (target as Element | null)?.closest?.('[data-pane]');
  if (!el) return undefined;
  const id = Number(el.getAttribute('data-pane'));
  return id === 0 || id === 1 ? id : undefined;
}

function modalBlocking(): boolean {
  return Boolean(dialogs.current) || ui.paletteOpen || imageViewer.isOpen || modalDepth() > 0;
}

/** mousedown / auxclick: swallow the browser's default back/forward. */
export function suppressSideButton(e: MouseEvent): void {
  if (isSideButton(e)) e.preventDefault();
}

/** mouseup: Back / Forward on the pane under the pointer, which also becomes active. */
export function handleSideButtonUp(e: MouseEvent): boolean {
  if (!isSideButton(e)) return false;
  e.preventDefault();
  if (modalBlocking()) return false;
  const id = paneIdFromTarget(e.target);
  if (id === undefined) return false;
  const pane = getPane(id);
  if (!pane) return false;
  ui.activate(id);
  if (e.button === 3) pane.back?.();
  else pane.forward?.();
  return true;
}
