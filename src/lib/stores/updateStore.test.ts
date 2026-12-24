import { beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/svelte';
import { invoke } from '@tauri-apps/api/core';
import UpdateNotice from '../components/UpdateNotice.svelte';
import UpdateSettingsSection from '../components/UpdateSettingsSection.svelte';
import { UpdateStore, updates } from './updateStore.svelte';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(async () => () => {}) }));

const offer = { version: '9.9.9', notes: '<img src=x onerror=alert(1)> **bold**' };

function backend(status: unknown, replies: Record<string, unknown> = {}): void {
  vi.mocked(invoke).mockImplementation(async (command: string) => {
    if (command === 'app_update_status') return status;
    const reply = replies[command];
    if (reply instanceof Error) throw { code: 'busy', message: reply.message };
    return reply;
  });
}

const calls = () => vi.mocked(invoke).mock.calls;

describe('update store and notice', () => {
  beforeEach(() => {
    cleanup();
    vi.mocked(invoke).mockReset();
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    updates.available = false;
    updates.offer = null;
    updates.dismissed = false;
    updates.message = '';
    updates.phase = 'idle';
  });

  it('stays hidden and asks for nothing without an update key', async () => {
    backend({ available: false, currentVersion: '1.0.0', offer: null });
    await updates.start();
    render(UpdateSettingsSection);
    render(UpdateNotice);
    await updates.check();
    await updates.install();
    expect(screen.queryByTestId('update-settings-section')).toBeNull();
    expect(screen.queryByTestId('update-notice')).toBeNull();
    expect(calls().map((c) => c[0])).toEqual(['app_update_status']);
  });

  it('offers without installing, and renders the notes as text', async () => {
    backend({ available: true, currentVersion: '1.0.0', offer });
    await updates.start();
    render(UpdateNotice);
    const notice = screen.getByTestId('update-notice');
    expect(notice.textContent).toContain('Ferrum 9.9.9 is available');
    expect(notice.textContent).toContain('<img src=x onerror=alert(1)>');
    expect(notice.querySelector('img')).toBeNull();
    expect(calls().map((c) => c[0])).toEqual(['app_update_status']);
  });

  it('installs with no argument and shows why the backend refused', async () => {
    backend(
      { available: true, currentVersion: '1.0.0', offer },
      { app_update_install: new Error('still running: copy') },
    );
    await updates.start();
    await updates.install();
    expect(updates.message).toBe('still running: copy');
    expect(updates.phase).toBe('idle');
    expect(calls().find((c) => c[0] === 'app_update_install')).toEqual(['app_update_install']);
  });

  it('says when there is nothing newer', async () => {
    backend({ available: true, currentVersion: '1.0.0', offer: null }, { app_update_check: null });
    const store = new UpdateStore();
    await store.start();
    await store.check();
    expect(store.message).toBe('Ferrum is up to date.');
    expect(store.offer).toBeNull();
  });
});
