import { describe, expect, it } from 'vitest';
import { hoverPreviewKind, placeHoverPreview, type Box } from './hoverPreview';

const VIEW = { width: 1000, height: 800 };
const PIC = { width: 300, height: 200 };

function expectInside(box: Box | null, view = VIEW) {
  expect(box).not.toBeNull();
  const b = box as Box;
  expect(b.width).toBeGreaterThanOrEqual(1);
  expect(b.height).toBeGreaterThanOrEqual(1);
  expect(b.x).toBeGreaterThanOrEqual(0);
  expect(b.y).toBeGreaterThanOrEqual(0);
  expect(b.x + b.width).toBeLessThanOrEqual(view.width);
  expect(b.y + b.height).toBeLessThanOrEqual(view.height);
}

describe('placeHoverPreview', () => {
  it('goes right-below the pointer when there is room', () => {
    const p = { x: 100, y: 100 };
    const box = placeHoverPreview(p, PIC, VIEW) as Box;
    expectInside(box);
    expect(box.x).toBeGreaterThanOrEqual(p.x);
    expect(box.y).toBeGreaterThanOrEqual(p.y);
    expect(box).toMatchObject({ width: 300, height: 200 });
  });

  it('flips to the left and up when the pointer is at the bottom-right corner', () => {
    const p = { x: 995, y: 795 };
    const box = placeHoverPreview(p, PIC, VIEW) as Box;
    expectInside(box);
    expect(box.x + box.width).toBeLessThanOrEqual(p.x);
    expect(box.y + box.height).toBeLessThanOrEqual(p.y);
  });

  it('flips to the left when the pointer is at the right edge', () => {
    const p = { x: 995, y: 100 };
    const box = placeHoverPreview(p, PIC, VIEW) as Box;
    expectInside(box);
    expect(box.x + box.width).toBeLessThanOrEqual(p.x);
    expect(box.y).toBeGreaterThanOrEqual(p.y);
  });

  it('flips upward when the pointer is at the bottom-left corner', () => {
    const p = { x: 5, y: 795 };
    const box = placeHoverPreview(p, PIC, VIEW) as Box;
    expectInside(box);
    expect(box.x).toBeGreaterThanOrEqual(p.x);
    expect(box.y + box.height).toBeLessThanOrEqual(p.y);
  });

  it('stays inside at the top-left corner', () => {
    const box = placeHoverPreview({ x: 0, y: 0 }, PIC, VIEW) as Box;
    expectInside(box);
  });

  it('shrinks a picture larger than the window and keeps its aspect ratio', () => {
    const natural = { width: 4000, height: 3000 };
    const view = { width: 800, height: 600 };
    const box = placeHoverPreview({ x: 400, y: 300 }, natural, view) as Box;
    expectInside(box, view);
    expect(box.width).toBeLessThan(natural.width);
    expect(Math.abs(box.width / box.height - natural.width / natural.height)).toBeLessThan(0.01);
  });

  it('never exceeds the max side, even when the window is large', () => {
    const box = placeHoverPreview(
      { x: 10, y: 10 },
      { width: 4000, height: 1000 },
      {
        width: 4000,
        height: 4000,
      },
    ) as Box;
    expect(box.width).toBeLessThanOrEqual(640);
  });

  it('stays inside a tiny window', () => {
    const view = { width: 60, height: 40 };
    for (const p of [
      { x: 30, y: 20 },
      { x: 0, y: 0 },
      { x: 59, y: 39 },
    ]) {
      const box = placeHoverPreview(p, PIC, view);
      expectInside(box, view);
    }
  });

  it('returns null when there is nothing to place', () => {
    expect(placeHoverPreview({ x: 1, y: 1 }, { width: 0, height: 10 }, VIEW)).toBeNull();
    expect(placeHoverPreview({ x: 1, y: 1 }, PIC, { width: 0, height: 0 })).toBeNull();
  });

  it('keeps a pointer that is off the window inside the window', () => {
    const box = placeHoverPreview({ x: -50, y: 2000 }, PIC, VIEW);
    expectInside(box);
  });
});

describe('hoverPreviewKind', () => {
  it('accepts images and videos, case-insensitively', () => {
    expect(hoverPreviewKind('photo.JPG', false)).toBe('image');
    expect(hoverPreviewKind('logo.svg', false)).toBe('image');
    expect(hoverPreviewKind('clip.MP4', false)).toBe('video');
    expect(hoverPreviewKind('clip.ogv', false)).toBe('video');
  });

  it('rejects folders, even with an image-like name', () => {
    expect(hoverPreviewKind('pics.png', true)).toBeNull();
  });

  it('rejects every other type', () => {
    expect(hoverPreviewKind('notes.txt', false)).toBeNull();
    expect(hoverPreviewKind('archive.zip', false)).toBeNull();
    expect(hoverPreviewKind('clip.mkv', false)).toBeNull(); // not served by the protocol
    expect(hoverPreviewKind('noext', false)).toBeNull();
  });
});
