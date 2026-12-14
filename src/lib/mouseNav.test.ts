// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { PaneApi } from './stores/panesRegistry.svelte';

const { handleSideButtonUp, suppressSideButton, paneIdFromTarget } = await import('./mouseNav');
const { registerPane } = await import('./stores/panesRegistry.svelte');
const { ui } = await import('./uiState.svelte');
const { dialogs } = await import('./stores/dialogStore.svelte');
const { imageViewer } = await import('./stores/imageViewerStore.svelte');

function pane() {
  return {
    path: 'C:\\x',
    selectedPaths: () => [],
    cursorEntry: () => undefined,
    refresh: () => {},
    newTab: () => {},
    closeCurrentTab: () => {},
    goUp: () => {},
    openCursorEntry: () => {},
    back: vi.fn(),
    forward: vi.fn(),
  } satisfies PaneApi;
}

let left: ReturnType<typeof pane>;
let right: ReturnType<typeof pane>;
let rightRow: HTMLElement;
let outside: HTMLElement;
const offs: Array<() => void> = [];

beforeEach(() => {
  document.body.innerHTML =
    '<div data-pane="0"><span id="l"></span></div><div data-pane="1"><span id="r"></span></div><p id="o"></p>';
  rightRow = document.getElementById('r')!;
  outside = document.getElementById('o')!;
  left = pane();
  right = pane();
  offs.push(registerPane(0, left), registerPane(1, right));
  ui.activePane = 0;
});
afterEach(() => {
  offs.splice(0).forEach((f) => f());
  dialogs.close();
  imageViewer.isOpen = false;
  ui.paletteOpen = false;
});

function ev(button: number, target: Element): MouseEvent {
  const e = new MouseEvent('mouseup', { button, bubbles: true, cancelable: true });
  Object.defineProperty(e, 'target', { value: target });
  return e;
}

describe('mouseNav (FER-602)', () => {
  it('resolves the pane id from the DOM target', () => {
    expect(paneIdFromTarget(rightRow)).toBe(1);
    expect(paneIdFromTarget(outside)).toBeUndefined();
    expect(paneIdFromTarget(null)).toBeUndefined();
  });

  it('button 3 goes back in the pane under the pointer and activates it', () => {
    const e = ev(3, rightRow);
    expect(handleSideButtonUp(e)).toBe(true);
    expect(right.back).toHaveBeenCalledTimes(1);
    expect(left.back).not.toHaveBeenCalled();
    expect(ui.activePane).toBe(1);
    expect(e.defaultPrevented).toBe(true);
  });

  it('button 4 goes forward', () => {
    handleSideButtonUp(ev(4, rightRow));
    expect(right.forward).toHaveBeenCalledTimes(1);
    expect(right.back).not.toHaveBeenCalled();
  });

  it('ignores other buttons and pointers outside a pane (but still blocks the default)', () => {
    expect(handleSideButtonUp(ev(0, rightRow))).toBe(false);
    const e = ev(3, outside);
    expect(handleSideButtonUp(e)).toBe(false);
    expect(e.defaultPrevented).toBe(true);
    expect(right.back).not.toHaveBeenCalled();
  });

  it('does nothing while the image viewer or the palette is open', () => {
    imageViewer.isOpen = true;
    const e = ev(3, rightRow);
    expect(handleSideButtonUp(e)).toBe(false);
    expect(e.defaultPrevented).toBe(true);
    imageViewer.isOpen = false;
    ui.paletteOpen = true;
    expect(handleSideButtonUp(ev(4, rightRow))).toBe(false);
    expect(right.forward).not.toHaveBeenCalled();
    expect(ui.activePane).toBe(0);
  });

  it('suppresses the default of mousedown/auxclick for buttons 3 and 4 only', () => {
    const d3 = new MouseEvent('mousedown', { button: 3, cancelable: true });
    suppressSideButton(d3);
    expect(d3.defaultPrevented).toBe(true);
    const d0 = new MouseEvent('mousedown', { button: 0, cancelable: true });
    suppressSideButton(d0);
    expect(d0.defaultPrevented).toBe(false);
  });
});
