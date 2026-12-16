// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { PaneApi } from './stores/panesRegistry.svelte';

const { applyShellOpen, applyShellOpens } = await import('./shellOpen');
const { registerPane } = await import('./stores/panesRegistry.svelte');
const { ui } = await import('./uiState.svelte');

function pane(path: string) {
  return {
    path,
    selectedPaths: () => [],
    cursorEntry: () => undefined,
    refresh: () => {},
    newTab: () => {},
    closeCurrentTab: () => {},
    goUp: () => {},
    openCursorEntry: () => {},
    openPath: vi.fn(),
    revealPath: vi.fn(),
    focusList: vi.fn(),
  } satisfies PaneApi;
}

let left: ReturnType<typeof pane>;
let right: ReturnType<typeof pane>;
const offs: Array<() => void> = [];

beforeEach(() => {
  left = pane('C:\\Users\\a');
  right = pane('D:\\Downloads\\');
  offs.push(registerPane(0, left), registerPane(1, right));
  ui.activePane = 0;
});
afterEach(() => offs.splice(0).forEach((f) => f()));

describe('applyShellOpen (FER-604)', () => {
  it('opens a folder in the active pane', () => {
    applyShellOpen({ path: 'E:\\Music', kind: 'folder' });
    expect(left.openPath).toHaveBeenCalledWith('E:\\Music');
    expect(right.openPath).not.toHaveBeenCalled();
    expect(ui.activePane).toBe(0);
  });

  it('reuses a pane that already shows the folder (case and trailing slash ignored)', () => {
    applyShellOpen({ path: 'd:/downloads', kind: 'folder' });
    expect(ui.activePane).toBe(1);
    expect(left.openPath).not.toHaveBeenCalled();
    expect(right.openPath).not.toHaveBeenCalled();
    expect(right.focusList).toHaveBeenCalled();
  });

  it('reveals a file in the pane showing its folder', () => {
    applyShellOpen({ path: 'D:\\Downloads\\a.zip', kind: 'reveal' });
    expect(ui.activePane).toBe(1);
    expect(right.revealPath).toHaveBeenCalledWith('D:\\Downloads\\a.zip');
    expect(left.revealPath).not.toHaveBeenCalled();
  });

  it('reveals a file elsewhere in the active pane', () => {
    applyShellOpen({ path: 'F:\\x\\b.txt', kind: 'reveal' });
    expect(ui.activePane).toBe(0);
    expect(left.revealPath).toHaveBeenCalledWith('F:\\x\\b.txt');
  });

  it('applies only the last request of a batch', () => {
    applyShellOpens([
      { path: 'E:\\one', kind: 'folder' },
      { path: 'E:\\two', kind: 'folder' },
    ]);
    expect(left.openPath).toHaveBeenCalledTimes(1);
    expect(left.openPath).toHaveBeenCalledWith('E:\\two');
    applyShellOpens([]);
    expect(left.openPath).toHaveBeenCalledTimes(1);
  });
});
