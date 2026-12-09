import { expect, test } from '@playwright/test';

test('arrow keys work right after choosing Grid from the View menu', async ({ page }) => {
  await page.goto('/');
  const pane = page.getByRole('region', { name: 'Left pane' });
  await expect(pane.locator('.row[data-path]').first()).toBeVisible();
  await pane.getByRole('button', { name: 'View: Details' }).click();
  await pane.getByRole('menuitemradio', { name: 'Grid', exact: true }).click();
  await expect(pane.locator('[data-pane-list]')).toBeFocused();
  const cells = pane.locator('.cell[data-path]');
  await expect(cells.nth(0)).toHaveClass(/cursor/);
  await page.keyboard.press('ArrowRight');
  await expect(cells.nth(1)).toHaveClass(/cursor/);
});
