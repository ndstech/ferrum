<script lang="ts">
  /**
   * FER-608 hover preview. After the pointer rests on an image in the file list or grid for
   * HOVER_PREVIEW_DELAY_MS, a large picture of it appears beside the pointer. Uses the same
   * sources as the thumbnails: `ferrum-media` grants for raster images, the bounded inline
   * queue for SVG. Videos have no frame source in the app, so they show nothing.
   *
   * The popup never takes focus or selection, has pointer-events: none, and hides at once on
   * any pointer press, key, wheel, scroll, drag, context menu, window blur, or when Quick View,
   * the image viewer or a dialog or menu is open. A picture that arrives after the pointer has
   * moved on is dropped.
   */
  import { untrack } from 'svelte';
  import type { Row } from '../stores/paneStore.svelte';
  import { ui } from '../uiState.svelte';
  import { imageViewer } from '../stores/imageViewerStore.svelte';
  import { contextMenu } from '../stores/contextMenuStore.svelte';
  import { dialogs } from '../stores/dialogStore.svelte';
  import { mediaGrantOne, mediaRevoke, newMediaScope } from '../ipc/media';
  import { createSvgThumbQueue, SVG_EXT } from '../ipc/svgThumbs';
  import {
    HOVER_PREVIEW_DELAY_MS,
    hoverPreviewKind,
    placeHoverPreview,
    type Box,
  } from '../hoverPreview';

  let {
    container,
    rows,
  }: {
    /** The element holding the file list or grid (cells carry `data-path`). */
    container: HTMLElement | undefined;
    rows: Row[];
  } = $props();

  // Fallback size for an SVG without intrinsic dimensions.
  const SVG_FALLBACK = 512;

  let shownPath: string | null = null; // the item the pointer rests on (null = none)
  let timer: ReturnType<typeof setTimeout> | null = null;
  let seq = 0; // bumps on every hide: a result from an older request is dropped
  let pointer = { x: 0, y: 0 };
  let src = $state('');
  let box = $state<Box | null>(null);
  let granted = false;
  let loadedId = 0;
  const scope = newMediaScope('hover');
  const svgQueue = createSvgThumbQueue('hover-svg', 1);
  let svgHandle: { cancel(): void } | null = null;

  const enabled = $derived(ui.hoverPreview);
  const blocked = $derived(
    ui.quickViewOpen || imageViewer.isOpen || contextMenu.isOpen || dialogs.current !== null,
  );
  const byPath = $derived(new Map(rows.map((r) => [r.entry.path, r])));

  function hide(): void {
    if (timer !== null) clearTimeout(timer);
    timer = null;
    seq++;
    shownPath = null;
    svgHandle?.cancel();
    svgHandle = null;
    if (granted) {
      granted = false;
      void mediaRevoke(scope);
    }
    src = '';
    box = null;
    loadedId = 0;
  }

  /** The pointer rests on `path` (a new item): restart the delay. */
  function start(path: string): void {
    hide();
    shownPath = path;
    timer = setTimeout(() => {
      timer = null;
      void show(path);
    }, HOVER_PREVIEW_DELAY_MS);
  }

  async function show(path: string): Promise<void> {
    const row = byPath.get(path);
    const kind = row ? hoverPreviewKind(row.entry.name, row.entry.isDir) : null;
    if (!enabled || blocked || kind !== 'image' || shownPath !== path) return;
    const id = ++seq;
    let url: string | null;
    if (SVG_EXT.test(path)) {
      const h = (svgHandle = svgQueue.request(path));
      url = await h.promise;
      if (svgHandle === h) svgHandle = null;
    } else {
      granted = true;
      url = await mediaGrantOne(path, scope);
    }
    // Dropped: the pointer moved on, a key/scroll/press hid the popup, or it was blocked.
    if (id !== seq || shownPath !== path || !url) return;
    loadedId = id;
    src = url;
  }

  /** The picture is decoded: place it beside the pointer, unless it went stale meanwhile. */
  function onLoad(e: Event): void {
    const img = e.currentTarget as HTMLImageElement;
    if (loadedId === 0 || loadedId !== seq) return;
    const natural = {
      width: img.naturalWidth || SVG_FALLBACK,
      height: img.naturalHeight || SVG_FALLBACK,
    };
    box = placeHoverPreview(pointer, natural, {
      width: window.innerWidth,
      height: window.innerHeight,
    });
    if (!box) hide();
  }

  // Keep the popup in sync with the settings and with the windows that take over the screen.
  $effect(() => {
    if (!enabled || blocked) untrack(hide);
  });

  // A new listing (navigation, refresh) forgets the item under the pointer.
  $effect(() => {
    void rows;
    untrack(hide);
  });

  // Pointer moves: a new item (re)starts the delay; leaving every item hides at once.
  $effect(() => {
    const el = container;
    if (!el) return;
    const onMove = (e: PointerEvent) => {
      pointer = { x: e.clientX, y: e.clientY };
      if (!enabled) return;
      const cell = (e.target as Element | null)?.closest?.('[data-path]');
      const path = cell?.getAttribute('data-path') ?? null;
      if (path === null) {
        if (shownPath !== null) hide();
        return;
      }
      if (path !== shownPath) start(path);
    };
    el.addEventListener('pointermove', onMove);
    el.addEventListener('pointerleave', hide);
    return () => {
      el.removeEventListener('pointermove', onMove);
      el.removeEventListener('pointerleave', hide);
      hide();
    };
  });

  // Anything that is not pointer resting on an item hides the popup at once (capture phase,
  // so it also sees events whose target is inside another window region).
  $effect(() => {
    const events = [
      'pointerdown',
      'mousedown',
      'keydown',
      'wheel',
      'scroll',
      'dragstart',
      'contextmenu',
    ] as const;
    for (const type of events)
      window.addEventListener(type, hide, { capture: true, passive: true });
    window.addEventListener('blur', hide);
    return () => {
      for (const type of events) window.removeEventListener(type, hide, { capture: true });
      window.removeEventListener('blur', hide);
    };
  });
</script>

{#if src}
  <img
    class="hoverPreview"
    class:pending={!box}
    {src}
    alt=""
    aria-hidden="true"
    draggable="false"
    onload={onLoad}
    onerror={hide}
    style:left={box ? `${box.x}px` : undefined}
    style:top={box ? `${box.y}px` : undefined}
    style:width={box ? `${box.width}px` : undefined}
    style:height={box ? `${box.height}px` : undefined}
  />
{/if}

<style>
  .hoverPreview {
    position: fixed;
    z-index: 9000;
    pointer-events: none;
    border-radius: var(--r);
    box-shadow: 0 6px 24px rgba(0, 0, 0, 0.35);
    background: var(--bg2, #1b1b1f);
    object-fit: contain;
  }
  /* Until the picture size is known it stays out of sight (it still loads and reports its size). */
  .hoverPreview.pending {
    visibility: hidden;
    width: 0;
    height: 0;
  }
</style>
