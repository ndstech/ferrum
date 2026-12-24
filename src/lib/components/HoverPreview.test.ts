/**
 * FER-608: hover preview behaviour with fake timers. A cell is a `[data-path]` element inside the
 * container, as in FileList / FileGrid.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render } from '@testing-library/svelte';
import { tick } from 'svelte';
import HoverPreview from './HoverPreview.svelte';
import { toRow } from '../stores/paneStore.svelte';
import { ui } from '../uiState.svelte';
import { contextMenu } from '../stores/contextMenuStore.svelte';
import type { FileEntry } from '../ipc/types';

const grant = vi.fn(async (path: string) => `http://ferrum-media.localhost/${path.length}`);
vi.mock('../ipc/media', async (importOriginal) => ({
  ...(await importOriginal<Record<string, unknown>>()),
  mediaGrantOne: (path: string) => grant(path),
  mediaRevoke: vi.fn(async () => {}),
}));

interface Item {
  name: string;
  isDir?: boolean;
}

function setup(items: Item[]) {
  const container = document.createElement('div');
  document.body.appendChild(container);
  const rows = items.map((it) => {
    const e: FileEntry = {
      name: it.name,
      path: `C:\\d\\${it.name}`,
      isDir: it.isDir ?? false,
      isSymlink: false,
      size: 1,
      modifiedMs: 1,
      hidden: false,
    };
    return toRow(e);
  });
  for (const r of rows) {
    const cell = document.createElement('div');
    cell.setAttribute('data-path', r.entry.path);
    container.appendChild(cell);
  }
  render(HoverPreview, { props: { container, rows } });
  const cells = [...container.children] as HTMLElement[];
  return { container, cells, paths: rows.map((r) => r.entry.path) };
}

function move(cell: HTMLElement, x = 100, y = 100) {
  cell.dispatchEvent(new MouseEvent('pointermove', { bubbles: true, clientX: x, clientY: y }));
}

function popup(): HTMLImageElement | null {
  return document.querySelector<HTMLImageElement>('img.hoverPreview');
}

beforeEach(() => {
  vi.useFakeTimers();
  grant.mockClear();
  ui.hoverPreview = true;
});

afterEach(() => {
  cleanup();
  document.body.innerHTML = '';
  vi.useRealTimers();
  ui.hoverPreview = false;
  ui.quickViewOpen = false;
  contextMenu.isOpen = false;
});

describe('HoverPreview', () => {
  it('shows the picture after the delay, not before', async () => {
    const { cells, paths } = setup([{ name: 'a.png' }]);
    move(cells[0]);
    await vi.advanceTimersByTimeAsync(399);
    expect(grant).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(grant).toHaveBeenCalledWith(paths[0]);

    await tick();
    const img = popup();
    expect(img).not.toBeNull();
    // jsdom has no layout or decoder: a load event stands in for the browser.
    img?.dispatchEvent(new Event('load'));
    await tick();
    expect(popup()?.classList.contains('pending')).toBe(false);
    expect(popup()?.style.width).not.toBe('');
  });

  it('restarts the delay when the pointer moves to another item', async () => {
    const { cells, paths } = setup([{ name: 'a.png' }, { name: 'b.jpg' }]);
    move(cells[0]);
    await vi.advanceTimersByTimeAsync(300);
    move(cells[1]);
    await vi.advanceTimersByTimeAsync(300);
    expect(grant).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(100);
    expect(grant).toHaveBeenCalledTimes(1);
    expect(grant).toHaveBeenCalledWith(paths[1]);
  });

  it('is cancelled by leaving the list', async () => {
    const { container, cells } = setup([{ name: 'a.png' }]);
    move(cells[0]);
    container.dispatchEvent(new Event('pointerleave'));
    await vi.advanceTimersByTimeAsync(500);
    expect(grant).not.toHaveBeenCalled();
  });

  it('is cancelled by scrolling', async () => {
    const { container, cells } = setup([{ name: 'a.png' }]);
    move(cells[0]);
    await vi.advanceTimersByTimeAsync(200);
    container.dispatchEvent(new Event('scroll'));
    await vi.advanceTimersByTimeAsync(500);
    expect(grant).not.toHaveBeenCalled();
  });

  it('is cancelled by a key press', async () => {
    const { cells } = setup([{ name: 'a.png' }]);
    move(cells[0]);
    await vi.advanceTimersByTimeAsync(200);
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown' }));
    await vi.advanceTimersByTimeAsync(500);
    expect(grant).not.toHaveBeenCalled();
  });

  it('is cancelled by a mouse button press', async () => {
    const { cells } = setup([{ name: 'a.png' }]);
    move(cells[0]);
    await vi.advanceTimersByTimeAsync(200);
    window.dispatchEvent(new MouseEvent('mousedown', { button: 0 }));
    await vi.advanceTimersByTimeAsync(500);
    expect(grant).not.toHaveBeenCalled();
  });

  it('does nothing while the setting is off', async () => {
    ui.hoverPreview = false;
    const { cells } = setup([{ name: 'a.png' }]);
    move(cells[0]);
    await vi.advanceTimersByTimeAsync(1000);
    expect(grant).not.toHaveBeenCalled();
  });

  it('does nothing for a folder or a .txt file', async () => {
    const { cells } = setup([{ name: 'pics.png', isDir: true }, { name: 'notes.txt' }]);
    move(cells[0]);
    await vi.advanceTimersByTimeAsync(1000);
    move(cells[1]);
    await vi.advanceTimersByTimeAsync(1000);
    expect(grant).not.toHaveBeenCalled();
    expect(popup()).toBeNull();
  });

  it('does nothing for a video, which has no frame source', async () => {
    const { cells } = setup([{ name: 'clip.mp4' }]);
    move(cells[0]);
    await vi.advanceTimersByTimeAsync(1000);
    expect(grant).not.toHaveBeenCalled();
  });

  it('does not show while Quick View is open', async () => {
    ui.quickViewOpen = true;
    const { cells } = setup([{ name: 'a.png' }]);
    move(cells[0]);
    await vi.advanceTimersByTimeAsync(1000);
    expect(grant).not.toHaveBeenCalled();
  });

  it('does not show while a context menu is open', async () => {
    contextMenu.isOpen = true;
    const { cells } = setup([{ name: 'a.png' }]);
    move(cells[0]);
    await vi.advanceTimersByTimeAsync(1000);
    expect(grant).not.toHaveBeenCalled();
  });

  it('drops a picture that finishes loading after the pointer has moved on', async () => {
    let resolveFirst: (url: string) => void = () => {};
    grant.mockImplementationOnce(
      () =>
        new Promise<string>((resolve) => {
          resolveFirst = resolve;
        }),
    );
    const { cells } = setup([{ name: 'a.png' }, { name: 'b.png' }]);
    move(cells[0]);
    await vi.advanceTimersByTimeAsync(400);
    expect(grant).toHaveBeenCalledTimes(1);

    move(cells[1]);
    resolveFirst('http://ferrum-media.localhost/late');
    await vi.advanceTimersByTimeAsync(0);
    await tick();
    expect(popup()).toBeNull();
  });
});
