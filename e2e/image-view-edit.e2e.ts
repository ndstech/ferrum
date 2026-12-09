import { test, expect, type Page } from '@playwright/test';

/**
 * Image viewer opened by Enter / double-click; E edits in the user's image editor, O opens the OS
 * default app. Tauri IPC is mocked with a tiny in-memory filesystem; every call is recorded in
 * `window.__calls`. The Rust gates and the program lookup are covered by cargo tests.
 */

function injectTauriMock(page: Page, editorError: boolean) {
  page.addInitScript((failEditor) => {
    const w = window as unknown as {
      __calls: { cmd: string; args: unknown }[];
      __TAURI_INTERNALS__: unknown;
    };
    w.__calls = [];
    const file = (name: string, dir: string) => ({
      name,
      path: `${dir}\\${name}`,
      isDir: false,
      isSymlink: false,
      size: 10,
      modifiedMs: 1700000000000,
      hidden: false,
    });
    const home = 'C:\\Users\\demo';
    const tree: Record<string, ReturnType<typeof file>[]> = {
      [home]: [file('a.svg', home), file('b.svg', home), file('notes.txt', home)],
    };
    w.__TAURI_INTERNALS__ = {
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
        w.__calls.push({ cmd, args });
        if (cmd === 'plugin:path|resolve_directory') return Promise.resolve(home);
        if (cmd === 'plugin:event|listen') return Promise.resolve(Math.floor(Math.random() * 1e9));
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
            downsampled: false,
            inline: true,
            mime: 'image/svg+xml',
            data: 'PHN2Zy8+',
            width: 0,
            height: 0,
            originalWidth: 0,
            originalHeight: 0,
          });
        }
        if (cmd === 'open_in_image_editor') {
          return failEditor
            ? Promise.reject({ code: 'notFound', message: 'Jepret not found. Set imageEditorPath' })
            : Promise.resolve(null);
        }
        if (cmd === 'open_external') return Promise.resolve(null);
        return Promise.reject(new Error(`Unknown command: ${cmd}`));
      },
    };
  }, editorError);
}

const calls = (page: Page, cmd: string) =>
  page.evaluate(
    (c) =>
      (window as unknown as { __calls: { cmd: string; args: unknown }[] }).__calls
        .filter((x) => x.cmd === c)
        .map((x) => x.args),
    cmd,
  );

test.describe('Image viewer open and edit', () => {
  let page: Page;
  const row = (name: string) =>
    page.getByRole('region', { name: 'Left pane' }).locator(`[data-path$="\\\\${name}"]`);
  const viewer = () => page.getByRole('dialog', { name: 'Image viewer' });

  async function open(editorError = false) {
    injectTauriMock(page, editorError);
    await page.goto('/');
    await expect(row('a.svg')).toBeVisible();
  }

  test.afterEach(async () => {
    await page.close();
  });

  test('Enter opens the viewer, arrows navigate, E edits, Esc closes', async ({ browser }) => {
    page = await browser.newPage();
    await open();
    await row('a.svg').click();
    await page.keyboard.press('Enter');
    await expect(viewer()).toBeVisible();
    await expect(viewer()).toContainText('1 / 2');
    expect(await calls(page, 'open_external')).toHaveLength(0);
    await page.keyboard.press('ArrowRight');
    await expect(viewer()).toContainText('2 / 2');
    await page.keyboard.press('ArrowLeft');
    await expect(viewer()).toContainText('1 / 2');
    await page.keyboard.press('End');
    await expect(viewer()).toContainText('2 / 2');
    await page.keyboard.press('Home');
    await expect(viewer()).toContainText('1 / 2');
    await page.keyboard.press('e');
    await expect.poll(() => calls(page, 'open_in_image_editor')).toHaveLength(1);
    expect(await calls(page, 'open_in_image_editor')).toEqual([{ path: 'C:\\Users\\demo\\a.svg' }]);
    await page.keyboard.press('Escape');
    await expect(viewer()).toBeHidden();
  });

  test('double-click opens the viewer; O opens the OS default app', async ({ browser }) => {
    page = await browser.newPage();
    await open();
    await row('b.svg').dblclick();
    await expect(viewer()).toBeVisible();
    await expect(viewer()).toContainText('2 / 2');
    await page.keyboard.press('o');
    await expect.poll(() => calls(page, 'open_external')).toHaveLength(1);
  });

  test('Shift+Enter opens with the OS app without the viewer', async ({ browser }) => {
    page = await browser.newPage();
    await open();
    await row('a.svg').click();
    await page.keyboard.press('Shift+Enter');
    await expect.poll(() => calls(page, 'open_external')).toHaveLength(1);
    await expect(viewer()).toBeHidden();
  });

  test('a missing editor shows a toast', async ({ browser }) => {
    page = await browser.newPage();
    await open(true);
    await row('a.svg').click();
    await page.keyboard.press('Enter');
    await page.keyboard.press('e');
    await expect(page.getByText('Jepret not found')).toBeVisible();
  });
});
