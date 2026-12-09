import { test, expect, type Page } from '@playwright/test';
import { deflateSync } from 'node:zlib';

/**
 * Image viewer UX: wheel zoom at the cursor, drag to pan, double-click, keys (I, R, 0, 1, ?).
 * IPC is mocked; `read_image_preview` returns a real 3000x2000 grey PNG (built here, tiny when
 * deflated) so the browser gives the <img> an intrinsic size and the zoom maths runs for real.
 */

function crc32(buf: Buffer): number {
  let c = ~0;
  for (const b of buf) {
    c ^= b;
    for (let k = 0; k < 8; k++) c = (c >>> 1) ^ (0xedb88320 & -(c & 1));
  }
  return ~c >>> 0;
}
function chunk(type: string, data: Buffer): Buffer {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const body = Buffer.concat([Buffer.from(type, 'ascii'), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body));
  return Buffer.concat([len, body, crc]);
}
function bigPng(w: number, h: number): string {
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(w, 0);
  ihdr.writeUInt32BE(h, 4);
  ihdr[8] = 8; // bit depth, colour type 0 (grey)
  const row = Buffer.concat([Buffer.from([0]), Buffer.alloc(w, 0x80)]);
  const raw = Buffer.concat(Array.from({ length: h }, () => row));
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', ihdr),
    chunk('IDAT', deflateSync(raw, { level: 9 })),
    chunk('IEND', Buffer.alloc(0)),
  ]).toString('base64');
}

function injectTauriMock(page: Page) {
  page.addInitScript(
    (png) => {
      const file = (name: string, dir: string) => ({
        name,
        path: `${dir}\\${name}`,
        isDir: false,
        isSymlink: false,
        size: 2048,
        modifiedMs: 1700000000000,
        hidden: false,
      });
      const home = 'C:\\Users\\demo';
      const tree: Record<string, ReturnType<typeof file>[]> = {
        [home]: [file('a.png', home), file('b.png', home), file('c.png', home)],
      };
      (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
        metadata: {
          currentWindow: { label: 'main' },
          currentWebview: { windowLabel: 'main', label: 'main' },
        },
        plugins: {},
        transformCallback: (cb: unknown) => {
          const id = Math.floor(Math.random() * 1e9);
          (window as unknown as Record<string, unknown>)[`_${id}`] = cb;
          return id;
        },
        invoke: (cmd: string, args: unknown) => {
          if (cmd === 'plugin:path|resolve_directory') return Promise.resolve(home);
          if (cmd === 'plugin:event|listen')
            return Promise.resolve(Math.floor(Math.random() * 1e9));
          if (cmd === 'watch_start' || cmd === 'watch_stop') return Promise.resolve(1);
          if (cmd === 'list_dir') {
            const p = String((args as { path: string }).path).replace(/\\$/, '');
            return tree[p]
              ? Promise.resolve(tree[p])
              : Promise.reject({ code: 'notFound', message: p });
          }
          if (cmd === 'list_drives') {
            return Promise.resolve([
              { label: 'System', path: 'C:\\', freeBytes: 1e9, totalBytes: 5e11 },
            ]);
          }
          if (cmd === 'read_image_preview') {
            return Promise.resolve({
              downsampled: true,
              mime: 'image/png',
              data: png,
              width: 3000,
              height: 2000,
              originalWidth: 3000,
              originalHeight: 2000,
            });
          }
          if (cmd === 'media_revoke') return Promise.resolve(null);
          return Promise.reject(new Error(`Unknown command: ${cmd}`));
        },
      };
    },
    bigPng(3000, 2000),
  );
}

test.describe('Image viewer UX', () => {
  let page: Page;
  const viewer = () => page.getByRole('dialog', { name: 'Image viewer' });
  const label = () => page.getByTestId('zoom-label');
  const stage = () => viewer().locator('.stage');
  const img = () => viewer().locator('img.image');
  const imgWidth = async () => (await img().boundingBox())!.width;

  test.beforeEach(async ({ browser }) => {
    page = await browser.newPage();
    injectTauriMock(page);
    await page.goto('/');
    const row = page.getByRole('region', { name: 'Left pane' }).locator('[data-path$="\\\\a.png"]');
    await expect(row).toBeVisible();
    await row.click();
    await page.keyboard.press('Enter');
    await expect(viewer()).toBeVisible();
    await expect(img()).toBeVisible();
    await expect(label()).toHaveText('Fit');
  });
  test.afterEach(async () => {
    await page.close();
  });

  test('the wheel zooms in and out, and returns to Fit', async () => {
    const fitW = await imgWidth();
    const box = (await stage().boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.wheel(0, -300);
    await expect(label()).not.toHaveText('Fit');
    await expect.poll(imgWidth).toBeGreaterThan(fitW * 1.2);
    await page.mouse.wheel(0, 600);
    await expect(label()).toHaveText('Fit'); // sticky Fit when zooming back out
    await expect.poll(imgWidth).toBeCloseTo(fitW, -1);
  });

  test('wheel zoom keeps the point under the cursor in place', async () => {
    await page.keyboard.press('1'); // large enough to scroll both ways, also after zooming out a bit
    await expect(label()).toHaveText('100%');
    const box = (await stage().boundingBox())!;
    const cx = box.x + box.width / 2 + 200;
    const cy = box.y + box.height / 2;
    const relX = async () => {
      const b = (await img().boundingBox())!;
      return (cx - b.x) / b.width;
    };
    const before = await relX();
    await page.mouse.move(cx, cy);
    await page.mouse.wheel(0, 300);
    await expect(label()).not.toHaveText('100%');
    await expect.poll(async () => Math.abs((await relX()) - before)).toBeLessThan(0.01);
  });

  test('1 = 100% pan by dragging, clamped; double-click goes back to Fit', async () => {
    await page.keyboard.press('1');
    await expect(label()).toHaveText('100%');
    expect(await imgWidth()).toBeCloseTo(3000, -1);
    const scroll = () => stage().evaluate((el) => ({ l: el.scrollLeft, t: el.scrollTop }));
    const start = await scroll();
    const box = (await stage().boundingBox())!;
    const x = box.x + box.width / 2;
    const y = box.y + box.height / 2;
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x - 150, y - 80, { steps: 5 });
    await page.mouse.up();
    const moved = await scroll();
    expect(moved.l).toBeGreaterThan(start.l + 100);
    expect(moved.t).toBeGreaterThan(start.t + 50);
    // dragging far beyond the edge cannot lose the image
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x + 5000, y + 5000, { steps: 3 });
    await page.mouse.up();
    expect(await scroll()).toEqual({ l: 0, t: 0 });
    await stage().dblclick({ position: { x: 100, y: 100 } });
    await expect(label()).toHaveText('Fit');
    await stage().dblclick({ position: { x: 100, y: 100 } });
    await expect(label()).toHaveText('100%');
  });

  test('Shift+arrows pan a zoomed image, plain arrows still change image', async () => {
    await page.keyboard.press('1');
    const left = () => stage().evaluate((el) => el.scrollLeft);
    const l0 = await left();
    await page.keyboard.press('Shift+ArrowRight');
    await expect.poll(left).toBeGreaterThan(l0);
    await expect(viewer()).toContainText('1 / 3');
    await page.keyboard.press('ArrowRight');
    await expect(viewer()).toContainText('2 / 3');
  });

  test('I toggles the info line, R rotates the view, ? shows help, Esc closes help then viewer', async () => {
    const info = viewer().getByTestId('viewer-info');
    await expect(info).toContainText('3000×2000');
    await page.keyboard.press('i');
    await expect(info).toBeHidden();
    await page.keyboard.press('i');
    await expect(info).toBeVisible();
    const stageH = (await stage().boundingBox())!.height;
    await page.keyboard.press('r');
    await expect(info).toContainText('rotated 90°');
    // rotated 90deg: the image's footprint is now tall, so Fit is limited by the stage height
    await expect.poll(async () => (await img().boundingBox())!.height).toBeCloseTo(stageH, -1);
    await page.keyboard.press('Shift+R');
    await expect(info).not.toContainText('rotated');
    await page.keyboard.press('?');
    await expect(viewer().getByTestId('viewer-help')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(viewer().getByTestId('viewer-help')).toBeHidden();
    await expect(viewer()).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(viewer()).toBeHidden();
  });

  test('hover arrows navigate; side mouse buttons are not required for them', async () => {
    await viewer().getByRole('button', { name: 'Next image' }).click({ force: true });
    await expect(viewer()).toContainText('2 / 3');
    await viewer().getByRole('button', { name: 'Previous image' }).click({ force: true });
    await expect(viewer()).toContainText('1 / 3');
  });
});
