/**
 * FER-608 hover preview: the type check and the popup placement. Pure functions, no DOM.
 * The popup itself lives in components/HoverPreview.svelte.
 */

export interface Size {
  width: number;
  height: number;
}

export interface Point {
  x: number;
  y: number;
}

export interface Box extends Size {
  x: number;
  y: number;
}

/** Pause on one item before the picture appears. */
export const HOVER_PREVIEW_DELAY_MS = 400;
/** Space between the pointer and the popup edge nearest to it. */
export const HOVER_PREVIEW_GAP = 16;
/** Keep this many pixels between the popup and the window edges. */
export const HOVER_PREVIEW_MARGIN = 8;
/** Largest side of the popup, before it is fitted into the free space. */
export const HOVER_PREVIEW_MAX = 640;

const IMAGE_EXT = /\.(png|jpe?g|gif|webp|bmp|ico|tiff?|svg)$/i;
// Only extensions the ferrum-media protocol serves (media_protocol.rs served_mime).
const VIDEO_EXT = /\.(mp4|m4v|mov|webm|ogv)$/i;

export type HoverKind = 'image' | 'video';

/** What the hover preview may show for an entry: images and videos, never folders. */
export function hoverPreviewKind(name: string, isDir: boolean): HoverKind | null {
  if (isDir) return null;
  if (IMAGE_EXT.test(name)) return 'image';
  if (VIDEO_EXT.test(name)) return 'video';
  return null;
}

export interface PlacementOptions {
  gap?: number;
  margin?: number;
  max?: number;
}

/**
 * Where the popup goes for a picture of `natural` size, given the pointer and the window.
 *
 * Right-below the pointer is preferred. Each axis flips to the other side when the picture does
 * not fit on the preferred side at its natural size. The picture is then scaled down, keeping its
 * aspect ratio, until it fits the free space on the chosen sides, the `max` side and the window.
 * The returned box always lies inside the viewport. Returns null when there is nothing to show.
 */
export function placeHoverPreview(
  pointer: Point,
  natural: Size,
  viewport: Size,
  options: PlacementOptions = {},
): Box | null {
  const gap = options.gap ?? HOVER_PREVIEW_GAP;
  const margin = options.margin ?? HOVER_PREVIEW_MARGIN;
  const max = options.max ?? HOVER_PREVIEW_MAX;
  const vw = viewport.width;
  const vh = viewport.height;
  if (!(vw >= 1 && vh >= 1) || !(natural.width > 0 && natural.height > 0)) return null;

  const px = clamp(pointer.x, 0, vw);
  const py = clamp(pointer.y, 0, vh);

  // Free space on each side of the pointer, outside the gap and the margin.
  const rightSpace = vw - margin - (px + gap);
  const leftSpace = px - gap - margin;
  const belowSpace = vh - margin - (py + gap);
  const aboveSpace = py - gap - margin;

  const goRight =
    rightSpace >= natural.width || (leftSpace < natural.width && rightSpace >= leftSpace);
  const goBelow =
    belowSpace >= natural.height || (aboveSpace < natural.height && belowSpace >= aboveSpace);

  const freeW = goRight ? rightSpace : leftSpace;
  const freeH = goBelow ? belowSpace : aboveSpace;

  const scale = Math.min(
    1,
    max / natural.width,
    max / natural.height,
    freeW / natural.width,
    freeH / natural.height,
    vw / natural.width,
    vh / natural.height,
  );
  const width = Math.max(1, Math.floor(natural.width * scale));
  const height = Math.max(1, Math.floor(natural.height * scale));

  const x = goRight ? px + gap : px - gap - width;
  const y = goBelow ? py + gap : py - gap - height;

  return {
    x: fitAxis(x, width, vw, margin),
    y: fitAxis(y, height, vh, margin),
    width,
    height,
  };
}

/** Clamp a start position so [start, start + size] stays in [0, length], preferring the margin. */
function fitAxis(start: number, size: number, length: number, margin: number): number {
  let lo = margin;
  let hi = length - margin - size;
  if (hi < lo) {
    lo = 0;
    hi = length - size;
  }
  return clamp(start, lo, Math.max(lo, hi));
}

function clamp(v: number, lo: number, hi: number): number {
  return Math.min(hi, Math.max(lo, v));
}
