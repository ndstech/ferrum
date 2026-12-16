/**
 * FER-604: show what the shell asked for (a folder opened from another app, or "Show in
 * folder"). A pane that already shows the folder is reused; otherwise the active pane navigates.
 */
import type { ShellOpenRequest } from './ipc/shellIntegration';
import { getPane } from './stores/panesRegistry.svelte';
import { ui, type PaneId } from './uiState.svelte';
import { parentOf } from './format';

const PANES: PaneId[] = [0, 1];

function key(p: string): string {
  const s = p.replace(/\//g, '\\').toLowerCase();
  const t = s.replace(/\\+$/, '');
  return /^[a-z]:$/.test(t) ? `${t}\\` : t;
}

/** The pane showing `dir`, the active one first. */
function paneShowing(dir: string): PaneId | undefined {
  const k = key(dir);
  const order = [ui.activePane, ...PANES.filter((p) => p !== ui.activePane)];
  return order.find((id) => {
    const pane = getPane(id);
    return pane !== undefined && key(pane.path) === k;
  });
}

export function applyShellOpen(req: ShellOpenRequest): void {
  if (req.kind === 'folder') {
    const showing = paneShowing(req.path);
    if (showing !== undefined) {
      ui.activate(showing);
      getPane(showing)?.focusList?.();
      return;
    }
    const pane = getPane(ui.activePane);
    pane?.openPath?.(req.path);
    pane?.focusList?.();
    return;
  }
  const parent = parentOf(req.path);
  const id = (parent ? paneShowing(parent) : undefined) ?? ui.activePane;
  ui.activate(id);
  const pane = getPane(id);
  pane?.revealPath?.(req.path);
  pane?.focusList?.();
}

/** Applies a batch: only the last request matters (each one navigates). */
export function applyShellOpens(reqs: ShellOpenRequest[]): void {
  const last = reqs[reqs.length - 1];
  if (last) applyShellOpen(last);
}
