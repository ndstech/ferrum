<script lang="ts">
  /**
   * FER-608 hover preview. After the pointer comes to rest on an image or video in the file list
   * or grid for HOVER_PREVIEW_DELAY_MS, a large picture of it appears beside the pointer.
   *
   * Sources: the same `ferrum-media` grants as the thumbnails (raster images, and videos for the
   * frame), and the bounded inline queue for SVG. A video is never played: a muted element with
   * no controls seeks to a frame near the start and is shown once that frame is decoded.
   *
   * The popup never takes focus or selection and has pointer-events: none. It hides at once on
   * any button press, key, wheel, scroll, drag, context menu, window blur, or when Quick View,
   * the image viewer or a dialog or menu is open. A result that arrives after the pointer has
   * moved on is dropped, and its grant is revoked on its own scope only.
   */
  import { untrack } from 'svelte';
  import type { Row } from '../stores/paneStore.svelte';
  import { ui } from '../uiState.svelte';
  import { imageViewer } from '../stores/imageViewerStore.svelte';
  import { contextMenu } from '../stores/contextMenuStore.svelte';
  import { dialogs } from '../stores/dialogStore.svelte';
  import { mediaGrantOne, mediaRevoke, newMediaScope } from '../ipc/media';
  import { createSvgThumbQueue, SVG_EXT } from '../ipc/svgThumbs';
  import { isPortablePath } from '../ipc/portable';
  import {
    HOVER_PREVIEW_DELAY_MS,
    hoverPreviewKind,
    placeHoverPreview,
    type Box,
    type HoverKind,
    type Size,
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
  // Video frame: one second in, or 10% of the length for a very short clip.
  const FRAME_SECONDS = 1;
  const FRAME_FRACTION = 0.1;

  let shownPath: string | null = null; // the item the pointer rests on (null = none)
  let timer: ReturnType<typeof setTimeout> | null = null;
  let seq = 0; // bumps on every hide: a result from an older request is dropped
  let pointer = { x: 0, y: 0 };
  let src = $state('');
  let kind = $state<HoverKind | null>(null);
  let box = $state<Box | null>(null);
  let videoEl = $state<HTMLVideoElement | null>(null);
  let loadedId = 0; // id of the request whose result is on screen (0 = none)
  let activeScope: string | null = null; // grant scope of the current request
  let awaitingSeek = false;
  const svgQueue = createSvgThumbQueue('hover-svg', 1);
  let svgHandle: { cancel(): void } | null = null;

  const enabled = $derived(ui.hoverPreview);
  const blocked = $derived(
    ui.quickViewOpen || imageViewer.isOpen || contextMenu.isOpen || dialogs.current !== null,
  );
  const byPath = $derived(new Map(rows.map((r) => [r.entry.path, r])));

  /** Pause, detach and reset a media element, as MediaPlayer does on release. */
  function release(m: HTMLMediaElement): void {
    try {
      m.pause();
    } catch {
      /* ignore */
    }
    m.removeAttribute('src');
    try {
      m.load();
    } catch {
      /* ignore */
    }
  }

  function hide(): void {
    if (timer !== null) clearTimeout(timer);
    timer = null;
    seq++;
    shownPath = null;
    svgHandle?.cancel();
    svgHandle = null;
    if (videoEl) release(videoEl);
    if (activeScope !== null) {
      void mediaRevoke(activeScope);
      activeScope = null;
    }
    src = '';
    kind = null;
    box = null;
    loadedId = 0;
    awaitingSeek = false;
  }

  /** The pointer rests on `path` (a new item): start the delay. */
  function start(path: string): void {
    hide();
    shownPath = path;
    arm(path);
  }

  /** (Re)start the delay for `path`. Each move while it is pending restarts it. */
  function arm(path: string): void {
    if (timer !== null) clearTimeout(timer);
    timer = setTimeout(() => {
      timer = null;
      void show(path);
    }, HOVER_PREVIEW_DELAY_MS);
  }

  async function show(path: string): Promise<void> {
    const row = byPath.get(path);
    const k = row ? hoverPreviewKind(row.entry.name, row.entry.isDir) : null;
    if (!enabled || blocked || !k || shownPath !== path || isPortablePath(path)) return;
    const id = ++seq;
    // One scope per request: revoking it never touches a newer request's grant.
    const scope = newMediaScope('hover');
    activeScope = scope;
    let url: string | null;
    if (k === 'image' && SVG_EXT.test(path)) {
      const h = (svgHandle = svgQueue.request(path));
      url = await h.promise;
      if (svgHandle === h) svgHandle = null;
    } else {
      url = await mediaGrantOne(path, scope);
    }
    if (id !== seq || shownPath !== path) {
      // Late: the pointer moved on or the popup was hidden. Revoke only this request's grant.
      void mediaRevoke(scope);
      return;
    }
    if (!url) {
      hide();
      return;
    }
    loadedId = id;
    kind = k;
    src = url;
  }

  function isCurrent(): boolean {
    return loadedId !== 0 && loadedId === seq;
  }

  /** Place the popup for a picture of `natural` size; hide when there is no room at all. */
  function placeFor(natural: Size): void {
    box = placeHoverPreview(pointer, natural, {
      width: window.innerWidth,
      height: window.innerHeight,
    });
    if (!box) hide();
  }

  function onImageLoad(e: Event): void {
    if (!isCurrent()) return;
    const img = e.currentTarget as HTMLImageElement;
    placeFor({
      width: img.naturalWidth || SVG_FALLBACK,
      height: img.naturalHeight || SVG_FALLBACK,
    });
  }

  // Video: never played. Seek to a frame, then show it. No seek possible: show at loadeddata.
  function onVideoMeta(e: Event): void {
    if (!isCurrent()) return;
    const v = e.currentTarget as HTMLVideoElement;
    if (!(v.videoWidth > 0 && v.videoHeight > 0)) {
      hide();
      return;
    }
    const d = v.duration;
    const at = Number.isFinite(d) && d > 0 ? Math.min(FRAME_SECONDS, d * FRAME_FRACTION) : 0;
    awaitingSeek = at > 0;
    if (awaitingSeek) v.currentTime = at;
  }

  function placeVideo(e: Event): void {
    if (!isCurrent() || box) return;
    const v = e.currentTarget as HTMLVideoElement;
    if (!(v.videoWidth > 0 && v.videoHeight > 0)) {
      hide();
      return;
    }
    placeFor({ width: v.videoWidth, height: v.videoHeight });
  }

  function onVideoSeeked(e: Event): void {
    awaitingSeek = false;
    placeVideo(e);
  }

  function onVideoLoadedData(e: Event): void {
    if (!awaitingSeek) placeVideo(e);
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

  // Pointer moves: a new item starts the delay; moving inside the same item restarts a pending
  // delay (the picture waits until the pointer rests); leaving every item hides at once.
  $effect(() => {
    const el = container;
    if (!el) return;
    const onMove = (e: PointerEvent) => {
      pointer = { x: e.clientX, y: e.clientY };
      if (!enabled) return;
      if (e.buttons !== 0) {
        hide(); // a press or drag in progress: no preview, and none is started
        return;
      }
      const cell = (e.target as Element | null)?.closest?.('[data-path]');
      const path = cell?.getAttribute('data-path') ?? null;
      if (path === null) {
        if (shownPath !== null) hide();
        return;
      }
      if (path !== shownPath) {
        start(path);
        return;
      }
      if (timer !== null) arm(path); // still at rest on the same item: keep waiting
    };
    el.addEventListener('pointermove', onMove);
    el.addEventListener('pointerleave', hide);
    return () => {
      el.removeEventListener('pointermove', onMove);
      el.removeEventListener('pointerleave', hide);
      hide();
    };
  });

  // Anything that is not the pointer resting on an item hides the popup at once (capture phase,
  // so it also sees events whose target is inside another region).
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

{#if src && kind === 'video'}
  <!-- Muted, no controls, no autoplay: only a still frame is ever shown. -->
  <video
    bind:this={videoEl}
    class="hoverPreview"
    class:pending={!box}
    {src}
    muted
    playsinline
    preload="auto"
    aria-hidden="true"
    onloadedmetadata={onVideoMeta}
    onloadeddata={onVideoLoadedData}
    onseeked={onVideoSeeked}
    onerror={hide}
    style:left={box ? `${box.x}px` : undefined}
    style:top={box ? `${box.y}px` : undefined}
    style:width={box ? `${box.width}px` : undefined}
    style:height={box ? `${box.height}px` : undefined}
  ></video>
{:else if src}
  <img
    class="hoverPreview"
    class:pending={!box}
    {src}
    alt=""
    aria-hidden="true"
    draggable="false"
    onload={onImageLoad}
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
