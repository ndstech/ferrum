import { describe, expect, it } from 'vitest';
import {
  clampScroll,
  clampZoom,
  viewerKeyAction,
  wheelZoomPercent,
  zoomAnchor,
  zoomStep,
} from './imageZoom';

const k = (key: string, o: Partial<KeyboardEvent> = {}) =>
  viewerKeyAction(
    { key, shiftKey: false, ctrlKey: false, metaKey: false, altKey: false, ...o },
    true,
  );

describe('zoomStep', () => {
  it('steps over the fixed levels from between-level values', () => {
    expect(zoomStep(60, 1)).toBe(75);
    expect(zoomStep(60, -1)).toBe(50);
    expect(zoomStep(400, 1)).toBeNull();
    expect(zoomStep(25, -1)).toBeNull();
  });
});

describe('clampZoom', () => {
  it('clamps to 25..400 but lets Fit lie outside', () => {
    expect(clampZoom(5, 100)).toBe(25);
    expect(clampZoom(900, 100)).toBe(400);
    expect(clampZoom(10, 10)).toBe(10);
    expect(clampZoom(900, 800)).toBe(800);
  });
});

describe('wheelZoomPercent', () => {
  it('zooms in for negative deltas and out for positive, smoothly', () => {
    const a = wheelZoomPercent(100, -100, 0, 50)!;
    const b = wheelZoomPercent(100, -10, 0, 50)!;
    expect(a).toBeGreaterThan(b);
    expect(b).toBeGreaterThan(100);
    expect(wheelZoomPercent(100, 100, 0, 50)!).toBeLessThan(100);
  });
  it('clamps at the ends', () => {
    expect(wheelZoomPercent(399, -200, 0, 100)).toBe(400);
    expect(wheelZoomPercent(26, 200, 0, 100)).toBe(25);
  });
  it('sticks to Fit when crossing it, and can leave it again', () => {
    expect(wheelZoomPercent(110, 100, 0, 100)).toBeNull(); // 110 -> 95 crosses Fit
  });
  it('treats line-mode deltas as larger than pixel deltas', () => {
    expect(wheelZoomPercent(100, -3, 1, 50)!).toBeGreaterThan(wheelZoomPercent(100, -3, 0, 50)!);
  });
  it('leaves Fit in either direction (current === fit never snaps back)', () => {
    expect(wheelZoomPercent(60, -4, 0, 60)!).toBeGreaterThan(60);
    expect(wheelZoomPercent(60, 4, 0, 60)!).toBeLessThan(60);
  });
});

describe('clampScroll', () => {
  it('keeps the offset inside the content', () => {
    expect(clampScroll(-5, 1000, 400)).toBe(0);
    expect(clampScroll(900, 1000, 400)).toBe(600);
    expect(clampScroll(50, 300, 400)).toBe(0);
  });
});

describe('zoomAnchor', () => {
  const base = { vw: 400, vh: 300, scrollLeft: 0, scrollTop: 0 };
  it('keeps the image point under the cursor fixed when growing', () => {
    // 800x600 image box at scroll 100,50; cursor at (200,100) -> image point (300,150) = 37.5% / 25%
    const r = zoomAnchor({
      ...base,
      scrollLeft: 100,
      scrollTop: 50,
      cx: 200,
      cy: 100,
      oldW: 800,
      oldH: 600,
      newW: 1600,
      newH: 1200,
    });
    expect(r.left).toBeCloseTo(0.375 * 1600 - 200);
    expect(r.top).toBeCloseTo(0.25 * 1200 - 100);
  });
  it('accounts for centring while the box is smaller than the stage', () => {
    // 200x100 box centred in 400x300 (offset 100,100); cursor on its centre (200,150).
    const r = zoomAnchor({
      ...base,
      cx: 200,
      cy: 150,
      oldW: 200,
      oldH: 100,
      newW: 1000,
      newH: 500,
    });
    expect(r.left).toBeCloseTo(500 - 200);
    expect(r.top).toBeCloseTo(250 - 150);
  });
  it('never scrolls past the content and goes to 0 when it fits again', () => {
    const r = zoomAnchor({
      ...base,
      scrollLeft: 600,
      scrollTop: 300,
      cx: 399,
      cy: 299,
      oldW: 1000,
      oldH: 600,
      newW: 300,
      newH: 200,
    });
    expect(r).toEqual({ left: 0, top: 0 });
  });
});

describe('viewerKeyAction', () => {
  it('plain arrows navigate, Shift+arrows pan only when overflowing', () => {
    expect(k('ArrowRight')).toEqual({ type: 'move', delta: 1 });
    expect(k('ArrowLeft')).toEqual({ type: 'move', delta: -1 });
    expect(k('ArrowRight', { shiftKey: true })).toEqual({ type: 'pan', dx: 80, dy: 0 });
    expect(k('ArrowUp', { shiftKey: true })).toEqual({ type: 'pan', dx: 0, dy: -80 });
    expect(
      viewerKeyAction(
        { key: 'ArrowLeft', shiftKey: true, ctrlKey: false, metaKey: false, altKey: false },
        false,
      ),
    ).toBeNull();
  });
  it('maps zoom, rotate, toggles and help', () => {
    expect(k('+')).toEqual({ type: 'zoomIn' });
    expect(k('-')).toEqual({ type: 'zoomOut' });
    expect(k('0')).toEqual({ type: 'fit' });
    expect(k('1')).toEqual({ type: 'actual' });
    expect(k('r')).toEqual({ type: 'rotate', dir: 1 });
    expect(k('R', { shiftKey: true })).toEqual({ type: 'rotate', dir: -1 });
    expect(k('i')).toEqual({ type: 'info' });
    expect(k('B', { shiftKey: true })).toEqual({ type: 'checker' });
    expect(k('?', { shiftKey: true })).toEqual({ type: 'help' });
  });
  it('only Ctrl+C is taken from Ctrl combos; Alt combos are not ours', () => {
    expect(k('c', { ctrlKey: true })).toEqual({ type: 'copy' });
    expect(k('e', { ctrlKey: true })).toBeNull();
    expect(k('c', { ctrlKey: true, shiftKey: true })).toBeNull();
    expect(k('ArrowRight', { altKey: true })).toBeNull();
    expect(k('x')).toBeNull();
  });
});
