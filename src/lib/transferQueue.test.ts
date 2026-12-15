/** FER-611: a starting Copy/Move shows the queue panel without taking focus, gated by a pref. */
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { cleanup, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import OpsPanel from './components/OpsPanel.svelte';
import { ops } from './stores/opsStore.svelte';
import { prefs } from './stores/prefsStore.svelte';
import { modalDepth, resetModalDepth } from './dialogKit';
import { revealQueueForTransfer } from './transferQueue';

beforeEach(() => {
  ops.panelOpen = false;
  prefs.fileOperations.openQueueOnTransfer = true;
});
afterEach(() => {
  cleanup();
  ops.panelOpen = false;
  resetModalDepth();
});

describe('revealQueueForTransfer', () => {
  it('opens the panel passively by default', () => {
    revealQueueForTransfer();
    expect(ops.panelOpen).toBe(true);
    expect(ops.panelPassive).toBe(true);
  });

  it('does nothing when the pref is off', () => {
    prefs.fileOperations.openQueueOnTransfer = false;
    revealQueueForTransfer();
    expect(ops.panelOpen).toBe(false);
  });

  it('leaves an already open panel untouched', () => {
    ops.panelOpen = true;
    revealQueueForTransfer();
    expect(ops.panelPassive).toBe(false);
  });

  it('an explicit open or close clears the passive mode', () => {
    revealQueueForTransfer();
    ops.panelOpen = true;
    expect(ops.panelPassive).toBe(false);
    ops.panelOpen = false;
    revealQueueForTransfer();
    ops.panelOpen = false;
    expect(ops.panelPassive).toBe(false);
  });

  it('keeps focus on the active element and does not mute shortcuts or add a scrim', async () => {
    const pane = document.createElement('button');
    document.body.append(pane);
    pane.focus();
    render(OpsPanel);
    revealQueueForTransfer();
    await tick();
    const panel = screen.getByRole('dialog', { name: 'Background Transfer Manager' });
    expect(panel.getAttribute('aria-modal')).toBe('false');
    expect(document.activeElement).toBe(pane);
    expect(modalDepth()).toBe(0);
    expect(document.querySelector('.scrim')).toBeNull();
    pane.remove();
  });

  it('a user-opened panel stays modal and takes focus', async () => {
    render(OpsPanel);
    ops.panelOpen = true;
    await tick();
    const panel = screen.getByRole('dialog', { name: 'Background Transfer Manager' });
    expect(panel.getAttribute('aria-modal')).toBe('true');
    expect(panel.contains(document.activeElement)).toBe(true);
    expect(modalDepth()).toBe(1);
  });
});
