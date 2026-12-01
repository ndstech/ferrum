import { expect, test } from '@playwright/test';

for (const view of ['Details', 'Grid', 'Thumbnails']) {
  test(`dragging a selected item in ${view} carries the full selection`, async ({ page }) => {
    await page.goto('/');
    const pane = page.getByRole('region', { name: 'Left pane' });
    const viewButton = pane.getByRole('button', { name: 'View: Details' });
    if (view === 'Grid') {
      await viewButton.click();
      await pane.getByRole('menuitemradio', { name: view, exact: true }).click();
    } else if (view === 'Thumbnails') {
      await expect(pane.locator('.row[data-path]').first()).toBeVisible();
      await page.keyboard.press('Control+Shift+F2');
      await expect(pane.locator('.cell[data-path]').first()).toBeVisible();
    }

    const first = pane.locator('[data-path$="README.md"]');
    const second = pane.locator('[data-path$="meeting-notes.md"]');
    await first.click({ modifiers: ['Control'] });
    await second.click({ modifiers: ['Control'] });
    const paths = [await first.getAttribute('data-path'), await second.getAttribute('data-path')];

    await page.evaluate(() => {
      document.addEventListener('dragstart', (event) => {
        const payload = event.dataTransfer?.getData('application/x-ferrum-entries');
        if (payload) document.body.dataset.dragPayload = payload;
      });
    });
    await expect(second).toHaveAttribute('draggable', 'true');
    const start = (await second.boundingBox())!;
    const target = (await page.getByRole('region', { name: 'Right pane' }).boundingBox())!;
    const x = start.x + 26;
    const y = start.y + start.height / 2;
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x + 20, y, { steps: 4 });
    await page.mouse.move(target.x + target.width / 2, y, { steps: 5 });
    await page.mouse.up();
    await expect(page.locator('body')).toHaveAttribute(
      'data-drag-payload',
      JSON.stringify({ paths }),
    );
  });
}
