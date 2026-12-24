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

const { grant, revoke } = vi.hoisted(() => ({
  grant: vi.fn(
    async (path: string, scope: string) => `http://ferrum-media.localhost/${path.length}${scope}`,
  ),
  revoke: vi.fn(async (scope: string) => `revoked:${scope}`),
}));
vi.mock('../ipc/media', async (importOriginal) => ({
  ...(await importOriginal<Record<string, unknown>>()),
  mediaGrantOne: (path: string, scope: string) => grant(path, scope),
  mediaRevoke: (scope: string) => revoke(scope),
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

function move(cell: HTMLElement, x = 100, y = 100, buttons = 0) {
  cell.dispatchEvent(
    new MouseEvent('pointermove', { bubbles: true, clientX: x, clientY: y, buttons }),
  );
}

function popup(): HTMLImageElement | null {
  return document.querySelector<HTMLImageElement>('img.hoverPreview');
}

function videoEl(): HTMLVideoElement | null {
  return document.querySelector<HTMLVideoElement>('video.hoverPreview');
}

/** jsdom has no media pipeline: give the element the metadata a browser would have. */
function fakeMedia(v: HTMLVideoElement, w = 640, h = 360, duration = 10) {
  Object.defineProperty(v, 'videoWidth', { value: w, configurable: true });
  Object.defineProperty(v, 'videoHeight', { value: h, configurable: true });
  Object.defineProperty(v, 'duration', { value: duration, configurable: true });
}

beforeEach(() => {
  vi.useFakeTimers();
  grant.mockClear();
  revoke.mockClear();
  ui.hoverPreview = true;
});

afterEach(() => {
  cleanup();
  document.body.innerHTML = '';
  vi.useRealTimers();
  vi.restoreAllMocks();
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
    expect(grant).toHaveBeenCalledWith(paths[0], expect.any(String));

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
    expect(grant).toHaveBeenCalledWith(paths[1], expect.any(String));
  });

  it('restarts the delay on movement inside the same item while it is pending', async () => {
    const { cells, paths } = setup([{ name: 'a.png' }]);
    move(cells[0], 10, 10);
    await vi.advanceTimersByTimeAsync(300);
    move(cells[0], 12, 12);
    await vi.advanceTimersByTimeAsync(300);
    expect(grant).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(100);
    expect(grant).toHaveBeenCalledWith(paths[0], expect.any(String));
  });

  it('does not start while a mouse button is held, and hides a visible popup', async () => {
    const { cells } = setup([{ name: 'a.png' }]);
    move(cells[0], 10, 10, 1);
    await vi.advanceTimersByTimeAsync(1000);
    expect(grant).not.toHaveBeenCalled();

    move(cells[0], 10, 10, 0);
    await vi.advanceTimersByTimeAsync(400);
    expect(grant).toHaveBeenCalledTimes(1);
    await tick();
    popup()?.dispatchEvent(new Event('load'));
    await tick();
    expect(popup()).not.toBeNull();

    move(cells[0], 10, 10, 1);
    await tick();
    expect(popup()).toBeNull();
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
    expect(videoEl()).toBeNull();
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

  it('revokes a late grant on its own scope and never a newer request scope', async () => {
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
    const firstScope = grant.mock.calls[0][1];

    move(cells[1]);
    await vi.advanceTimersByTimeAsync(400);
    const secondScope = grant.mock.calls[1][1];
    expect(secondScope).not.toBe(firstScope);

    resolveFirst('http://ferrum-media.localhost/late');
    await vi.advanceTimersByTimeAsync(0);
    await tick();
    // The late result revokes its own scope (after the hide that already ran for it) ...
    expect(revoke.mock.calls.filter((c) => c[0] === firstScope).length).toBeGreaterThanOrEqual(2);
    // ... and the newer request's scope is never revoked while its item is still resting.
    expect(revoke).not.toHaveBeenCalledWith(secondScope);
  });

  describe('videos', () => {
    it('shows a still frame and never calls play()', async () => {
      const play = vi.spyOn(HTMLMediaElement.prototype, 'play').mockResolvedValue(undefined);
      const { cells, paths } = setup([{ name: 'clip.mp4' }]);
      move(cells[0]);
      await vi.advanceTimersByTimeAsync(400);
      expect(grant).toHaveBeenCalledWith(paths[0], expect.any(String));
      await tick();

      const v = videoEl();
      expect(v).not.toBeNull();
      expect(v?.muted).toBe(true);
      expect(v?.hasAttribute('controls')).toBe(false);
      expect(v?.hasAttribute('autoplay')).toBe(false);
      expect(v?.classList.contains('pending')).toBe(true);

      if (v) fakeMedia(v, 640, 360, 10);
      v?.dispatchEvent(new Event('loadedmetadata'));
      expect(v?.currentTime).toBe(1); // one second in, for a clip longer than 10 s
      v?.dispatchEvent(new Event('seeked'));
      await tick();
      expect(videoEl()?.classList.contains('pending')).toBe(false);
      expect(videoEl()?.style.width).toBe('640px'); // natural size, no shrink needed here
      expect(play).not.toHaveBeenCalled();
    });

    it('shows a short clip at 10% of its length', async () => {
      const { cells } = setup([{ name: 'short.webm' }]);
      move(cells[0]);
      await vi.advanceTimersByTimeAsync(400);
      await tick();
      const v = videoEl();
      if (v) fakeMedia(v, 320, 240, 4);
      v?.dispatchEvent(new Event('loadedmetadata'));
      expect(v?.currentTime).toBeCloseTo(0.4);
    });

    it('shows at loadeddata when no seek is possible (unknown duration)', async () => {
      const { cells } = setup([{ name: 'live.mp4' }]);
      move(cells[0]);
      await vi.advanceTimersByTimeAsync(400);
      await tick();
      const v = videoEl();
      if (v) fakeMedia(v, 320, 240, Number.NaN);
      v?.dispatchEvent(new Event('loadedmetadata'));
      v?.dispatchEvent(new Event('loadeddata'));
      await tick();
      expect(videoEl()?.classList.contains('pending')).toBe(false);
    });

    it('shows nothing when the video errors', async () => {
      const play = vi.spyOn(HTMLMediaElement.prototype, 'play').mockResolvedValue(undefined);
      const { cells } = setup([{ name: 'broken.mp4' }]);
      move(cells[0]);
      await vi.advanceTimersByTimeAsync(400);
      await tick();
      videoEl()?.dispatchEvent(new Event('error'));
      await tick();
      expect(videoEl()).toBeNull();
      expect(play).not.toHaveBeenCalled();
    });

    it('releases the video element on hide', async () => {
      const load = vi.spyOn(HTMLMediaElement.prototype, 'load').mockImplementation(() => {});
      const pause = vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {});
      const { container, cells } = setup([{ name: 'clip.mp4' }]);
      move(cells[0]);
      await vi.advanceTimersByTimeAsync(400);
      await tick();
      expect(videoEl()).not.toBeNull();
      container.dispatchEvent(new Event('pointerleave'));
      expect(pause).toHaveBeenCalled();
      expect(load).toHaveBeenCalled();
      await tick();
      expect(videoEl()).toBeNull();
    });
  });
});
