<script lang="ts">
  /**
   * F3 image viewer (FER-593): a full-window overlay with Fit and fixed zoom steps. The image
   * always comes from `read_image_preview`: SVG as inline bytes, big rasters downsampled to 2048 px.
   * It is shown only as `<img src="data:...">` (an <img> never runs SVG script nor loads external
   * resources); SVG must never go through `{@html}`, `<object>`, `<embed>`, `<iframe>`, a blob URL
   * or a CSS background. Modal (`use:dialog`): the panes behind get no key presses.
   * Viewer UX: wheel zoom at the cursor, drag/Shift+arrow pan, rotate (view only), preloaded
   * neighbours (at most the previous and next one, cancelled on navigation), info bar, checkerboard.
   */
  import { tick, untrack } from 'svelte';
  import { dialog } from '../dialogKit';
  import { imageViewer } from '../stores/imageViewerStore.svelte';
  import { mediaRevoke, newMediaScope } from '../ipc/media';
  import { readImagePreview, imagePreviewSrc, type ImagePreview } from '../ipc/previewImage';
  import { SVG_EXT } from '../ipc/svgThumbs';
  import {
    zoomStep,
    wheelZoomPercent,
    zoomAnchor,
    clampScroll,
    viewerKeyAction,
    type ViewerKeyAction,
  } from '../imageZoom';
  import { openInImageEditor } from '../ipc/imageEditor';
  import { shell } from '../stores/shellStore.svelte';
  import { toast } from '../stores/toastStore.svelte';
  import { copyText } from '../clipboard';
  import { formatSize } from '../format';

  const path = $derived(imageViewer.isOpen ? imageViewer.path : undefined);
  const name = $derived(path ? (path.split(/[\\/]/).pop() ?? path) : '');
  const isSvg = $derived(path ? SVG_EXT.test(path) : false);

  let info = $state<ImagePreview | null>(null);
  let src = $state('');
  /** The path `src` / `info` belong to (the previous image stays on screen until the next is ready). */
  let shownPath = $state('');
  let error = $state('');
  let loading = $state(false);
  /** null = Fit, else a percentage (a ZOOM_LEVELS step or any value from the wheel). */
  let zoom = $state<number | null>(null);
  let natW = $state(0);
  let natH = $state(0);
  let vw = $state(0);
  let vh = $state(0);
  let stage = $state<HTMLElement | undefined>();
  /** View rotation in quarter turns (display only, never saved). */
  let rot = $state(0);
  let showInfo = $state(true);
  let checker = $state(false);
  let showHelp = $state(false);
  let dragging = $state(false);

  interface Loaded {
    info: ImagePreview;
    src: string;
    scope: string;
    warm?: HTMLImageElement;
  }
  /** Preloaded neighbours (bounded to the previous and next image) and the loads in flight. */
  // Deliberately not reactive: plain bookkeeping, never rendered.
  // eslint-disable-next-line svelte/prefer-svelte-reactivity
  const preloaded = new Map<string, Loaded>();
  // eslint-disable-next-line svelte/prefer-svelte-reactivity
  const inflight = new Map<string, () => void>();

  async function fetchImage(p: string, scope: string) {
    const r = await readImagePreview(p);
    const s = await imagePreviewSrc(p, r, scope);
    if (!s) throw new Error('This image cannot be shown');
    return { info: r, src: s };
  }

  function dropPreloads(keep: readonly string[]) {
    for (const [p, l] of preloaded) {
      if (keep.includes(p)) continue;
      preloaded.delete(p);
      void mediaRevoke(l.scope);
    }
    for (const [p, cancel] of inflight) {
      if (keep.includes(p)) continue;
      inflight.delete(p);
      cancel();
    }
  }

  function preload(p: string) {
    if (preloaded.has(p) || inflight.has(p)) return;
    const scope = newMediaScope('viewer');
    let stale = false;
    inflight.set(p, () => {
      stale = true;
      void mediaRevoke(scope);
    });
    fetchImage(p, scope)
      .then((r) => {
        if (stale) return;
        inflight.delete(p);
        const l: Loaded = { ...r, scope };
        if (typeof Image !== 'undefined') {
          l.warm = new Image();
          l.warm.src = r.src;
          void l.warm.decode?.().catch(() => {});
        }
        preloaded.set(p, l);
      })
      .catch(() => {
        // A failed preload is silent: the image is loaded (and its error shown) when navigated to.
        if (stale) return;
        inflight.delete(p);
        void mediaRevoke(scope);
      });
  }

  // One load per shown image; the grants of its scope are revoked when the viewer closes or
  // moves on. State is reset untracked so the effect depends on the path only.
  $effect(() => {
    const p = path;
    if (!p) {
      untrack(() => {
        dropPreloads([]);
        info = null;
        src = '';
        shownPath = '';
        showHelp = false;
      });
      return;
    }
    let scope = '';
    let stale = false;
    untrack(() => {
      inflight.get(p)?.();
      inflight.delete(p);
      error = '';
      rot = 0;
      const hit = preloaded.get(p);
      if (hit) {
        preloaded.delete(p);
        scope = hit.scope;
        info = hit.info;
        src = hit.src;
        shownPath = p;
        loading = false;
        zoom = null;
        natW = 0;
        natH = 0;
        return;
      }
      scope = newMediaScope('viewer');
      loading = true;
      const mine = scope;
      fetchImage(p, mine)
        .then((r) => {
          if (stale) return;
          info = r.info;
          src = r.src;
          shownPath = p;
          zoom = null;
          natW = 0;
          natH = 0;
          loading = false;
        })
        .catch((e: unknown) => {
          if (stale) return;
          src = '';
          info = null;
          error = e instanceof Error ? e.message : String(e);
          loading = false;
        });
    });
    return () => {
      stale = true;
      void mediaRevoke(scope);
    };
  });

  // Once the shown image is ready, warm up its neighbours (next first) and drop the rest.
  $effect(() => {
    if (!imageViewer.isOpen || !info || shownPath !== path) return;
    const i = imageViewer.index;
    const wanted = [imageViewer.paths[i + 1], imageViewer.paths[i - 1]].filter(
      (x): x is string => typeof x === 'string',
    );
    untrack(() => {
      dropPreloads(wanted);
      for (const w of wanted) preload(w);
    });
  });

  const quarter = $derived(rot % 2 === 1);
  const effW = $derived(quarter ? natH : natW);
  const effH = $derived(quarter ? natW : natH);
  const known = $derived(natW > 0 && natH > 0 && vw > 0 && vh > 0);
  /** Scale that shows the whole image: never above 100% for rasters, SVG may grow to the window. */
  const fitScale = $derived(known ? Math.min(vw / effW, vh / effH, isSvg ? Infinity : 1) : 1);
  const fitPercent = $derived(fitScale * 100);
  const scale = $derived(zoom === null ? fitScale : zoom / 100);
  /** Outer box in px (the rotated image's footprint); the <img> sits centred in it. */
  const boxStyle = $derived.by(() => {
    if (natW > 0 && natH > 0) {
      return `width:${Math.max(1, effW * scale)}px;height:${Math.max(1, effH * scale)}px`;
    }
    const f = zoom === null ? 1 : zoom / 100;
    return vw > 0 && vh > 0 ? `width:${vw * f}px;height:${vh * f}px` : 'width:100%;height:100%';
  });
  const imgStyle = $derived.by(() => {
    const turn = `rotate(${rot * 90}deg)`;
    return natW > 0 && natH > 0
      ? `width:${Math.max(1, natW * scale)}px;height:${Math.max(1, natH * scale)}px;transform:translate(-50%,-50%) ${turn}`
      : `width:100%;height:100%;object-fit:contain;transform:${turn}`;
  });
  const overflowing = $derived(
    natW > 0 && natH > 0 && (effW * scale > vw + 1 || effH * scale > vh + 1),
  );
  const zoomLabel = $derived(zoom === null ? 'Fit' : `${Math.round(zoom)}%`);
  const dims = $derived.by(() => {
    if (shownPath !== path || !info) return '';
    const w = info.originalWidth > 0 ? info.originalWidth : natW;
    const h = info.originalHeight > 0 ? info.originalHeight : natH;
    return w > 0 && h > 0 ? `${w}×${h}` : '';
  });
  const fileSize = $derived(path !== undefined ? imageViewer.sizes[path] : undefined);
  const infoLine = $derived(
    [dims, fileSize !== undefined ? formatSize(fileSize) : '', rot ? `rotated ${rot * 90}°` : '']
      .filter(Boolean)
      .join(' · '),
  );

  /**
   * Zoom to `next` (null = Fit), keeping the image point under (cx, cy) fixed; the stage centre
   * when no cursor is given.
   */
  async function applyZoom(next: number | null, cx?: number, cy?: number) {
    const el = stage;
    const oldW = effW * scale;
    const oldH = effH * scale;
    const newScale = next === null ? fitScale : next / 100;
    const before = el ? { left: el.scrollLeft, top: el.scrollTop } : { left: 0, top: 0 };
    zoom = next;
    if (!el || !known) return;
    await tick();
    const pos = zoomAnchor({
      scrollLeft: before.left,
      scrollTop: before.top,
      cx: cx ?? el.clientWidth / 2,
      cy: cy ?? el.clientHeight / 2,
      oldW,
      oldH,
      newW: effW * newScale,
      newH: effH * newScale,
      vw: el.clientWidth,
      vh: el.clientHeight,
    });
    el.scrollLeft = pos.left;
    el.scrollTop = pos.top;
  }

  function step(dir: 1 | -1, cx?: number, cy?: number) {
    const next = zoomStep(zoom ?? fitPercent, dir);
    if (next !== null) void applyZoom(next, cx, cy);
  }

  function stageXY(e: { clientX: number; clientY: number }) {
    const r = stage?.getBoundingClientRect();
    return { x: e.clientX - (r?.left ?? 0), y: e.clientY - (r?.top ?? 0) };
  }

  /** Double-click: Fit <-> 100% (200% when Fit already is 100%) at the clicked point. */
  function toggleZoom(e: MouseEvent) {
    if (!known) return;
    const { x, y } = stageXY(e);
    const target = Math.abs(fitPercent - 100) < 1 ? 200 : 100;
    void applyZoom(zoom === null ? target : null, x, y);
  }

  function onload(e: Event) {
    const img = e.currentTarget as HTMLImageElement;
    natW = img.naturalWidth;
    natH = img.naturalHeight;
  }

  async function rotate(dir: 1 | -1) {
    rot = (rot + dir + 4) % 4;
    const el = stage;
    if (!el) return;
    await tick();
    el.scrollLeft = Math.max(0, (el.scrollWidth - el.clientWidth) / 2);
    el.scrollTop = Math.max(0, (el.scrollHeight - el.clientHeight) / 2);
  }

  function panBy(dx: number, dy: number) {
    const el = stage;
    if (!el) return;
    el.scrollLeft = clampScroll(el.scrollLeft + dx, el.scrollWidth, el.clientWidth);
    el.scrollTop = clampScroll(el.scrollTop + dy, el.scrollHeight, el.clientHeight);
  }

  /** E: hand the shown file to the user's image editor (Jepret). Never blocks; errors become a toast. */
  function editCurrent() {
    const p = path;
    if (!p) return;
    openInImageEditor(p).catch((e: unknown) => {
      toast.show(e instanceof Error ? e.message : String(e), 6000);
    });
  }

  /** O: the OS default app for the shown file. */
  function openExternally() {
    const p = path;
    if (p) void shell.openFileExternal(p);
  }

  /** Ctrl+C: no safe backend path copies image data, so the file path goes to the clipboard as text. */
  async function copyPath() {
    const p = path;
    if (!p) return;
    toast.show((await copyText(p)) ? 'Path copied' : 'Could not copy the path', 2500);
  }

  function run(a: ViewerKeyAction) {
    switch (a.type) {
      case 'move':
        return imageViewer.move(a.delta);
      case 'first':
        return imageViewer.first();
      case 'last':
        return imageViewer.last();
      case 'zoomIn':
        return step(1);
      case 'zoomOut':
        return step(-1);
      case 'fit':
        return void applyZoom(null);
      case 'actual':
        return void applyZoom(100);
      case 'pan':
        return panBy(a.dx, a.dy);
      case 'rotate':
        return void rotate(a.dir);
      case 'info':
        showInfo = !showInfo;
        return;
      case 'checker':
        checker = !checker;
        return;
      case 'help':
        showHelp = !showHelp;
        return;
      case 'edit':
        return editCurrent();
      case 'open':
        return openExternally();
      case 'copy':
        return void copyPath();
      case 'close':
        return imageViewer.close();
    }
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.defaultPrevented || e.isComposing) return;
    const a = viewerKeyAction(e, overflowing);
    if (!a) return;
    e.preventDefault();
    e.stopPropagation();
    run(a);
  }

  // The wheel zooms at the cursor (non-passive so the webview itself does not scroll/zoom).
  function wheelZoom(node: HTMLElement) {
    function onwheel(e: WheelEvent) {
      e.preventDefault();
      if (!src || e.deltaY === 0) return;
      const { x, y } = stageXY(e);
      const next = wheelZoomPercent(zoom ?? fitPercent, e.deltaY, e.deltaMode, fitPercent);
      if (next === zoom || (next === null && zoom === null)) return;
      void applyZoom(next, x, y);
    }
    node.addEventListener('wheel', onwheel, { passive: false });
    return { destroy: () => node.removeEventListener('wheel', onwheel) };
  }

  // Drag-to-pan when the image is larger than the stage (Pointer Events: mouse, touch and pen).
  let drag: { x: number; y: number; left: number; top: number } | null = null;
  function onpointerdown(e: PointerEvent) {
    if (e.button !== 0 || !stage || !overflowing) return;
    drag = { x: e.clientX, y: e.clientY, left: stage.scrollLeft, top: stage.scrollTop };
    dragging = true;
    stage.setPointerCapture?.(e.pointerId);
    e.preventDefault();
  }
  function onpointermove(e: PointerEvent) {
    if (!drag || !stage) return;
    stage.scrollLeft = clampScroll(drag.left - (e.clientX - drag.x), stage.scrollWidth, vw);
    stage.scrollTop = clampScroll(drag.top - (e.clientY - drag.y), stage.scrollHeight, vh);
  }
  function onpointerup(e: PointerEvent) {
    drag = null;
    dragging = false;
    stage?.releasePointerCapture?.(e.pointerId);
  }

  // Mouse side buttons: back / forward = previous / next image (and no webview history jump).
  function onmousedown(e: MouseEvent) {
    if (e.button === 3 || e.button === 4) e.preventDefault();
  }
  function onmouseup(e: MouseEvent) {
    if (e.button !== 3 && e.button !== 4) return;
    e.preventDefault();
    imageViewer.move(e.button === 3 ? -1 : 1);
  }

  const atFirst = $derived(imageViewer.index <= 0);
  const atLast = $derived(imageViewer.index >= imageViewer.paths.length - 1);

  const HELP: readonly [string, string][] = [
    ['← →  PgUp PgDn', 'Previous / next image'],
    ['Home  End', 'First / last image'],
    ['Wheel  + −', 'Zoom (wheel zooms at the cursor)'],
    ['0  F', 'Fit to window'],
    ['1', 'Actual size (100%)'],
    ['Double-click', 'Toggle Fit and 100% at that point'],
    ['Drag  Shift+arrows', 'Pan a zoomed image'],
    ['R  Shift+R', 'Rotate the view (not saved)'],
    ['I', 'Show / hide the info line'],
    ['B', 'Checkerboard behind transparency'],
    ['Ctrl+C', 'Copy the file path'],
    ['E', 'Edit in Jepret'],
    ['O', 'Open with the default app'],
    ['Mouse back / forward', 'Previous / next image'],
    ['?', 'This help'],
    ['Esc', 'Close (closes this help first)'],
  ];
</script>

{#if imageViewer.isOpen}
  <div
    class="viewer"
    role="dialog"
    aria-modal="true"
    aria-label="Image viewer"
    tabindex="-1"
    use:dialog={{
      onEscape: () => {
        if (showHelp) showHelp = false;
        else imageViewer.close();
      },
      onEnter: () => imageViewer.close(),
    }}
    onkeydown={onKeydown}
    {onmousedown}
    {onmouseup}
  >
    <div class="bar">
      <span class="name" title={path}>{name}</span>
      <span class="pos mono">{imageViewer.index + 1} / {imageViewer.paths.length}</span>
      <span class="grow"></span>
      {#if info?.downsampled}
        <span class="note" title="Shown from a smaller copy">
          downsampled from {info.originalWidth}×{info.originalHeight}
        </span>
      {/if}
      <button type="button" aria-label="Zoom out" title="Zoom out (-)" onclick={() => step(-1)}
        >−</button
      >
      <span class="zoom mono" aria-live="polite" data-testid="zoom-label">{zoomLabel}</span>
      <button type="button" aria-label="Zoom in" title="Zoom in (+)" onclick={() => step(1)}
        >+</button
      >
      <button type="button" title="Fit to window (0)" onclick={() => void applyZoom(null)}
        >Fit</button
      >
      <button type="button" title="Actual size (1)" onclick={() => void applyZoom(100)}>100%</button
      >
      <button
        type="button"
        aria-label="Keyboard shortcuts"
        title="Shortcuts (?)"
        onclick={() => (showHelp = !showHelp)}>?</button
      >
      <button
        type="button"
        aria-label="Close image viewer"
        title="Close (Esc)"
        onclick={() => imageViewer.close()}>✕</button
      >
    </div>
    <div class="stagewrap">
      <div
        class="stage"
        role="presentation"
        class:pan={overflowing}
        class:dragging
        bind:this={stage}
        bind:clientWidth={vw}
        bind:clientHeight={vh}
        use:wheelZoom
        {onpointerdown}
        {onpointermove}
        {onpointerup}
        onpointercancel={onpointerup}
        ondblclick={toggleZoom}
      >
        {#if error}
          <p class="msg error" role="alert">{error}</p>
        {:else if src}
          <div class="box" class:checker style={boxStyle}>
            <img
              class="image"
              {src}
              alt="Image {name}"
              style={imgStyle}
              {onload}
              draggable="false"
            />
          </div>
        {:else if loading}
          <p class="msg">Loading…</p>
        {/if}
      </div>
      {#if !atFirst}
        <button
          type="button"
          class="edge prev"
          aria-label="Previous image"
          title="Previous (←)"
          onclick={() => imageViewer.move(-1)}>‹</button
        >
      {/if}
      {#if !atLast}
        <button
          type="button"
          class="edge next"
          aria-label="Next image"
          title="Next (→)"
          onclick={() => imageViewer.move(1)}>›</button
        >
      {/if}
      {#if showInfo && (infoLine || name)}
        <div class="infoline mono" data-testid="viewer-info">
          {name}{infoLine ? ` · ${infoLine}` : ''}
        </div>
      {/if}
      {#if showHelp}
        <div class="help" role="region" aria-label="Keyboard shortcuts" data-testid="viewer-help">
          <h2>Image viewer shortcuts</h2>
          <dl>
            {#each HELP as [k, d] (k)}
              <dt><kbd>{k}</kbd></dt>
              <dd>{d}</dd>
            {/each}
          </dl>
        </div>
      {/if}
    </div>
    <div class="hints" data-testid="viewer-hints">
      <span><kbd>←</kbd> <kbd>→</kbd> previous / next</span>
      <span><kbd>Wheel</kbd> zoom</span>
      <span><kbd>E</kbd> edit in Jepret</span>
      <span><kbd>O</kbd> open with default app</span>
      <span><kbd>?</kbd> help</span>
      <span><kbd>Esc</kbd> close</span>
    </div>
  </div>
{/if}

<style>
  .viewer {
    position: fixed;
    inset: 0;
    z-index: 62;
    display: flex;
    flex-direction: column;
    background: var(--elev);
    color: var(--text);
    outline: none;
  }
  .bar {
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 10px;
    border-bottom: 1px solid var(--line);
    font-size: calc(12.5px + var(--uiStep, 0px));
  }
  .name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 600;
  }
  .grow {
    flex: 1;
  }
  .pos,
  .zoom,
  .note {
    color: var(--text3);
    white-space: nowrap;
  }
  .zoom {
    min-width: 42px;
    text-align: center;
    color: var(--text2);
  }
  .mono {
    font-family: 'Geist Mono', monospace;
    font-size: calc(11.5px + var(--uiStep, 0px));
  }
  button {
    min-width: 26px;
    height: 24px;
    padding: 0 8px;
    border: 1px solid var(--line2);
    border-radius: var(--r);
    background: transparent;
    color: var(--text);
    font: inherit;
    cursor: default;
  }
  button:hover {
    background: var(--hover2);
  }
  button:focus-visible {
    outline: 2px solid var(--accentLine);
    outline-offset: 1px;
  }
  .stagewrap {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
  }
  .stage {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    overflow: auto;
  }
  .stage.pan {
    cursor: grab;
    touch-action: none;
  }
  .stage.dragging {
    cursor: grabbing;
  }
  .box {
    position: relative;
    flex: none;
    margin: auto; /* centred when smaller than the stage, scrollable when larger */
  }
  .box.checker {
    background-color: #fff;
    background-image:
      linear-gradient(45deg, #cfcfcf 25%, transparent 25%, transparent 75%, #cfcfcf 75%),
      linear-gradient(45deg, #cfcfcf 25%, transparent 25%, transparent 75%, #cfcfcf 75%);
    background-size: 16px 16px;
    background-position:
      0 0,
      8px 8px;
  }
  .image {
    display: block;
    position: absolute;
    left: 50%;
    top: 50%;
    max-width: none;
    user-select: none;
  }
  .edge {
    position: absolute;
    top: 50%;
    transform: translateY(-50%);
    width: 40px;
    height: 72px;
    padding: 0;
    font-size: 28px;
    line-height: 1;
    border-radius: var(--r);
    background: color-mix(in srgb, var(--elev) 80%, transparent);
    opacity: 0;
    transition: opacity 120ms;
  }
  .edge.prev {
    left: 8px;
  }
  .edge.next {
    right: 22px; /* clear of a vertical scrollbar */
  }
  .stagewrap:hover .edge,
  .edge:focus-visible {
    opacity: 0.85;
  }
  .infoline {
    position: absolute;
    left: 8px;
    bottom: 6px;
    max-width: calc(100% - 60px);
    padding: 2px 8px;
    border-radius: var(--r);
    background: color-mix(in srgb, var(--elev) 80%, transparent);
    color: var(--text2);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    pointer-events: none;
  }
  .help {
    position: absolute;
    inset: 0;
    margin: auto;
    width: min(460px, calc(100% - 24px));
    height: fit-content;
    max-height: calc(100% - 24px);
    overflow: auto;
    padding: 10px 16px 14px;
    border: 1px solid var(--line2);
    border-radius: var(--r);
    background: var(--elev);
    box-shadow: 0 8px 28px rgba(0, 0, 0, 0.35);
    font-size: calc(12.5px + var(--uiStep, 0px));
  }
  .help h2 {
    margin: 0 0 8px;
    font-size: inherit;
  }
  .help dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 5px 14px;
    margin: 0;
  }
  .help dd {
    margin: 0;
    color: var(--text2);
  }
  .msg {
    margin: auto;
    font-size: calc(12.5px + var(--uiStep, 0px));
    color: var(--text3);
    word-break: break-word;
  }
  .error {
    color: var(--red);
  }
  .hints {
    flex: none;
    display: flex;
    gap: 16px;
    padding: 4px 10px;
    border-top: 1px solid var(--line);
    color: var(--text3);
    font-size: calc(11.5px + var(--uiStep, 0px));
  }
  kbd {
    font-family: 'Geist Mono', monospace;
    padding: 0 4px;
    border: 1px solid var(--line2);
    border-radius: var(--r);
    color: var(--text2);
  }
</style>
