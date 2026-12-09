/** FER-593: zoom steps of the image viewer, in percent. */
export const ZOOM_LEVELS: readonly number[] = [25, 50, 75, 100, 150, 200, 300, 400];

/**
 * The next fixed level above (`dir` 1) or below (-1) `current` percent, which may sit between
 * levels (Fit). Null when there is none in that direction (already at the end).
 */
export function zoomStep(current: number, dir: 1 | -1): number | null {
  const eps = 0.5;
  const next =
    dir === 1
      ? ZOOM_LEVELS.find((z) => z > current + eps)
      : [...ZOOM_LEVELS].reverse().find((z) => z < current - eps);
  return next ?? null;
}

export const MIN_ZOOM = ZOOM_LEVELS[0];
export const MAX_ZOOM = ZOOM_LEVELS[ZOOM_LEVELS.length - 1];

/** Keep a zoom percentage inside the supported range (a small Fit may sit below 25, a big SVG Fit above 400). */
export function clampZoom(percent: number, fitPercent: number): number {
  const lo = Math.min(MIN_ZOOM, fitPercent);
  const hi = Math.max(MAX_ZOOM, fitPercent);
  return Math.min(hi, Math.max(lo, percent));
}

/**
 * Wheel zoom: exponential in the wheel delta (smooth for touchpads, ~16% per notch), clamped.
 * Returns the new percentage, or null for Fit: Fit is "sticky", a zoom that would cross the
 * Fit scale (within 2%) lands on it. `current` is the percent now shown (Fit counts as `fit`).
 */
export function wheelZoomPercent(
  current: number,
  deltaY: number,
  deltaMode: number,
  fit: number,
): number | null {
  const unit = deltaMode === 1 ? 16 : deltaMode === 2 ? 100 : 1;
  const dy = Math.max(-200, Math.min(200, deltaY * unit));
  const next = clampZoom(current * Math.exp(-dy * 0.0015), fit);
  const lo = fit * 0.98;
  const hi = fit * 1.02;
  if ((current > hi && next <= hi) || (current < lo && next >= lo)) return null;
  return next;
}

export interface Anchor {
  scrollLeft: number;
  scrollTop: number;
  /** Cursor inside the stage's client box. */
  cx: number;
  cy: number;
  /** Image box before / after, and the stage's client size, all in px. */
  oldW: number;
  oldH: number;
  newW: number;
  newH: number;
  vw: number;
  vh: number;
}

/** Scroll offset in 0..max(0, content - view). */
export function clampScroll(pos: number, content: number, view: number): number {
  return Math.min(Math.max(0, content - view), Math.max(0, pos));
}

/**
 * New scroll offsets that keep the image point under the cursor fixed while the box resizes.
 * A box smaller than the stage is centred (margin auto), so it contributes an offset instead.
 */
export function zoomAnchor(a: Anchor): { left: number; top: number } {
  const axis = (scroll: number, c: number, oldS: number, newS: number, view: number) => {
    const oldOff = Math.max(0, (view - oldS) / 2);
    const newOff = Math.max(0, (view - newS) / 2);
    const f = oldS > 0 ? (scroll + c - oldOff) / oldS : 0.5;
    return clampScroll(f * newS + newOff - c, newS, view);
  };
  return {
    left: axis(a.scrollLeft, a.cx, a.oldW, a.newW, a.vw),
    top: axis(a.scrollTop, a.cy, a.oldH, a.newH, a.vh),
  };
}

export type ViewerKeyAction =
  | { type: 'move'; delta: number }
  | { type: 'first' | 'last' | 'zoomIn' | 'zoomOut' | 'fit' | 'actual' }
  | { type: 'pan'; dx: number; dy: number }
  | { type: 'rotate'; dir: 1 | -1 }
  | { type: 'info' | 'checker' | 'help' | 'edit' | 'open' | 'copy' | 'close' };

export const PAN_STEP = 80;

/** Pure key map of the viewer. Plain arrows stay previous/next; Shift+arrows pan when `overflowing`. */
export function viewerKeyAction(
  e: { key: string; shiftKey: boolean; ctrlKey: boolean; metaKey: boolean; altKey: boolean },
  overflowing: boolean,
): ViewerKeyAction | null {
  if (e.ctrlKey || e.metaKey) {
    return !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'c' ? { type: 'copy' } : null;
  }
  if (e.altKey) return null;
  if (e.shiftKey && e.key.startsWith('Arrow')) {
    if (!overflowing) return null;
    const dx = e.key === 'ArrowLeft' ? -PAN_STEP : e.key === 'ArrowRight' ? PAN_STEP : 0;
    const dy = e.key === 'ArrowUp' ? -PAN_STEP : e.key === 'ArrowDown' ? PAN_STEP : 0;
    return { type: 'pan', dx, dy };
  }
  switch (e.key) {
    case 'ArrowRight':
    case 'PageDown':
      return { type: 'move', delta: 1 };
    case 'ArrowLeft':
    case 'PageUp':
      return { type: 'move', delta: -1 };
    case 'Home':
      return { type: 'first' };
    case 'End':
      return { type: 'last' };
    case '+':
    case '=':
      return { type: 'zoomIn' };
    case '-':
      return { type: 'zoomOut' };
    case '0':
    case 'f':
    case 'F':
      return { type: 'fit' };
    case '1':
      return { type: 'actual' };
    case 'r':
      return { type: 'rotate', dir: 1 };
    case 'R':
      return { type: 'rotate', dir: -1 };
    case 'i':
    case 'I':
      return { type: 'info' };
    case 'b':
    case 'B':
      return { type: 'checker' };
    case '?':
      return { type: 'help' };
    case 'e':
    case 'E':
      return { type: 'edit' };
    case 'o':
    case 'O':
      return { type: 'open' };
    case 'F3':
      return { type: 'close' };
  }
  return null;
}
