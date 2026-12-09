import { test, expect, type Page } from '@playwright/test';

/**
 * Audio player bar. IPC is mocked; `media_grant` returns a token and the ferrum-media URL is served
 * by Playwright as a real 3 s silent WAV (the browser can decode it), the way the backend would,
 * including Range support. What cannot be checked here: real WebView2 codecs, audible output.
 */

function wav(seconds: number): Buffer {
  const rate = 8000;
  const n = rate * seconds;
  const b = Buffer.alloc(44 + n);
  b.write('RIFF', 0);
  b.writeUInt32LE(36 + n, 4);
  b.write('WAVEfmt ', 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(rate, 24);
  b.writeUInt32LE(rate, 28);
  b.writeUInt16LE(1, 32);
  b.writeUInt16LE(8, 34);
  b.write('data', 36);
  b.writeUInt32LE(n, 40);
  b.fill(0x80, 44);
  return b;
}

async function setup(page: Page) {
  await page.addInitScript(() => {
    const file = (name: string, dir: string) => ({
      name,
      path: `${dir}\\${name}`,
      isDir: false,
      isSymlink: false,
      size: 24044,
      modifiedMs: 1700000000000,
      hidden: false,
    });
    const home = 'C:\\Users\\demo';
    const tree: Record<string, ReturnType<typeof file>[]> = {
      [home]: [
        file('a.wav', home),
        file('b.wav', home),
        file('c.wma', home),
        file('d.wav', home),
        file('notes.txt', home),
      ],
      [`${home}\\other`]: [file('x.txt', `${home}\\other`)],
    };
    (tree[home] as unknown[]).unshift({
      name: 'other',
      path: `${home}\\other`,
      isDir: true,
      isSymlink: false,
      size: 0,
      modifiedMs: 1700000000000,
      hidden: false,
    });
    const w = window as unknown as Record<string, unknown>;
    w.__calls = [] as string[];
    w.__TAURI_INTERNALS__ = {
      metadata: {
        currentWindow: { label: 'main' },
        currentWebview: { windowLabel: 'main', label: 'main' },
      },
      plugins: {},
      convertFileSrc: (token: string, proto: string) => `http://${proto}.localhost/${token}`,
      transformCallback: (cb: unknown) => {
        const id = Math.floor(Math.random() * 1e9);
        w[`_${id}`] = cb;
        return id;
      },
      invoke: (cmd: string, args: { path?: string; paths?: string[] }) => {
        (w.__calls as string[]).push(cmd + ':' + JSON.stringify(args ?? {}));
        if (cmd === 'plugin:path|resolve_directory') return Promise.resolve(home);
        if (cmd === 'plugin:event|listen') return Promise.resolve(Math.floor(Math.random() * 1e9));
        if (cmd === 'watch_start' || cmd === 'watch_stop') return Promise.resolve(1);
        if (cmd === 'list_dir') {
          const p = String(args.path).replace(/\\$/, '');
          return tree[p]
            ? Promise.resolve(tree[p])
            : Promise.reject({ code: 'notFound', message: p });
        }
        if (cmd === 'list_drives') {
          return Promise.resolve([
            { label: 'System', path: 'C:\\', freeBytes: 1e9, totalBytes: 5e11 },
          ]);
        }
        if (cmd === 'media_grant') {
          return Promise.resolve(
            (args.paths ?? []).map((_, i) => (Date.now() + i).toString(16).padStart(32, '0')),
          );
        }
        if (cmd === 'media_revoke') return Promise.resolve(0);
        if (cmd === 'open_external') return Promise.resolve(null);
        return Promise.reject(new Error(`Unknown command: ${cmd}`));
      },
    };
  });
  const body = wav(3);
  await page.route('http://ferrum-media.localhost/**', (route) => {
    const range = route.request().headers()['range'];
    const m = range ? /bytes=(\d+)-(\d*)/.exec(range) : null;
    const base = { 'content-type': 'audio/wav', 'accept-ranges': 'bytes' };
    if (!m) return route.fulfill({ status: 200, headers: base, body });
    const s = Number(m[1]);
    const e = m[2] ? Math.min(Number(m[2]), body.length - 1) : body.length - 1;
    return route.fulfill({
      status: 206,
      headers: { ...base, 'content-range': `bytes ${s}-${e}/${body.length}` },
      body: body.subarray(s, e + 1),
    });
  });
}

test.describe('Audio player bar', () => {
  let page: Page;
  const bar = () => page.getByTestId('audio-player');
  const row = (name: string) =>
    page.getByRole('region', { name: 'Left pane' }).locator(`[data-path$="\\\\${name}"]`);

  test.beforeEach(async ({ browser }) => {
    page = await browser.newPage();
    await setup(page);
    await page.goto('/');
    await expect(row('a.wav')).toBeVisible();
  });
  test.afterEach(async () => {
    await page.close();
  });

  test('Enter plays in the bar (non-modal); only audio files form the list', async () => {
    await row('b.wav').click();
    await page.keyboard.press('Enter');
    await expect(bar()).toBeVisible();
    await expect(page.getByTestId('audio-name')).toHaveText('b.wav');
    await expect(page.getByTestId('audio-index')).toHaveText('2/3');
    await expect(page.getByTestId('audio-toggle')).toHaveAttribute('aria-label', 'Pause');
    await expect(page.getByTestId('audio-time')).toContainText('/ 0:03');
    // Non-modal: the panes still react.
    await row('notes.txt').click();
    await expect(row('notes.txt')).toBeVisible();
  });

  test('double-click plays; Shift+Enter does not use the player', async () => {
    await row('a.wav').dblclick();
    await expect(page.getByTestId('audio-name')).toHaveText('a.wav');
    await page.getByTestId('audio-close').click();
    await expect(bar()).toBeHidden();
    await row('a.wav').click();
    await page.keyboard.press('Shift+Enter');
    await expect(bar()).toBeHidden();
    expect(await page.evaluate(() => (window as never as { __calls: string[] }).__calls)).toEqual(
      expect.arrayContaining([expect.stringContaining('open_external')]),
    );
  });

  test('a format the webview cannot decode keeps the OS default app', async () => {
    await row('c.wma').click();
    await page.keyboard.press('Enter');
    await expect(bar()).toBeHidden();
  });

  test('pause, next/previous, seek and volume from the bar', async () => {
    await row('a.wav').dblclick();
    await expect(page.getByTestId('audio-toggle')).toHaveAttribute('aria-label', 'Pause');
    await page.getByTestId('audio-toggle').click();
    await expect(page.getByTestId('audio-toggle')).toHaveAttribute('aria-label', 'Play');
    await page.getByTestId('audio-next').click();
    await expect(page.getByTestId('audio-name')).toHaveText('b.wav');
    await page.getByTestId('audio-prev').click();
    await expect(page.getByTestId('audio-name')).toHaveText('a.wav');
    // Seek bar: set to 2 s
    await page.getByTestId('audio-seek').fill('2');
    await expect(page.getByTestId('audio-time')).toContainText('0:02');
    // Wheel over the volume lowers it
    const vol = page.getByTestId('audio-volume');
    await vol.hover();
    await page.mouse.wheel(0, 100);
    await expect.poll(async () => Number(await vol.inputValue())).toBeLessThan(1);
    await page.getByTestId('audio-mute').click();
    await expect(page.getByTestId('audio-mute')).toHaveAttribute('aria-pressed', 'true');
  });

  test('auto-advances at the end of a track', async () => {
    await row('a.wav').dblclick();
    await page.getByTestId('audio-seek').fill('2.9');
    await expect(page.getByTestId('audio-name')).toHaveText('b.wav', { timeout: 8000 });
  });

  test('keeps playing while another folder is open; Space on the focused bar toggles', async () => {
    await row('a.wav').dblclick();
    await expect(page.getByTestId('audio-toggle')).toHaveAttribute('aria-label', 'Pause');
    await row('other').dblclick();
    await expect(row('x.txt')).toBeVisible();
    await expect(bar()).toBeVisible();
    await bar().focus();
    await page.keyboard.press('Space');
    await expect(page.getByTestId('audio-toggle')).toHaveAttribute('aria-label', 'Play');
    await page.keyboard.press('Space');
    await expect(page.getByTestId('audio-toggle')).toHaveAttribute('aria-label', 'Pause');
  });

  test('registry shortcuts work with the pane focused', async () => {
    await row('a.wav').dblclick();
    await row('d.wav').click();
    await page.keyboard.press('Control+Shift+P');
    await expect(page.getByTestId('audio-toggle')).toHaveAttribute('aria-label', 'Play');
    await page.keyboard.press('Control+Shift+ArrowRight');
    await expect(page.getByTestId('audio-name')).toHaveText('b.wav');
    await page.keyboard.press('Control+Shift+M');
    await expect(page.getByTestId('audio-mute')).toHaveAttribute('aria-pressed', 'true');
    await page.keyboard.press('Control+Shift+S');
    await expect(bar()).toBeHidden();
  });
});
