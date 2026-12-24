/**
 * FER-607: "Open in VS Code" and "Open Terminal Here as Administrator" in the palette.
 */
import { beforeEach, describe, expect, it, vi } from 'vitest';

const invokeMock = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...a: unknown[]) => invokeMock(...a) }));

import { getAction, isEnabled, runAction, searchActions } from './actions';
import { registerPane, type PaneApi } from './stores/panesRegistry.svelte';
import { dialogs } from './stores/dialogStore.svelte';
import { ui } from './uiState.svelte';

const IDS = ['commands.vscode', 'commands.adminPrompt'];

function fakePane(overrides: Partial<PaneApi> = {}): PaneApi {
  return {
    path: 'C:\\work dir',
    selectedPaths: () => ['C:\\work dir\\cursor.txt'],
    markedPaths: () => [],
    cursorEntry: () => ({ name: 'cursor.txt', path: 'C:\\work dir\\cursor.txt', isDir: false }),
    refresh: () => {},
    newTab: () => {},
    closeCurrentTab: () => {},
    goUp: () => {},
    openCursorEntry: () => {},
    ...overrides,
  };
}

beforeEach(() => {
  invokeMock.mockReset();
  invokeMock.mockResolvedValue(undefined);
  (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
  registerPane(0, fakePane());
  registerPane(1, fakePane());
  ui.activePane = 0;
  ui.terminal = 'auto';
  dialogs.close();
});

describe('palette', () => {
  it('finds both commands', () => {
    expect(searchActions('vscode').map((a) => a.id)).toContain('commands.vscode');
    expect(searchActions('administrator').map((a) => a.id)).toContain('commands.adminPrompt');
  });

  it('opens the active folder in VS Code when nothing is marked', async () => {
    runAction(getAction('commands.vscode')!);
    await vi.waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith('open_in_vscode', { paths: ['C:\\work dir'] }),
    );
  });

  it('opens the marked items in VS Code', async () => {
    const marked = ['C:\\work dir\\a b', 'C:\\work dir\\c&d.txt'];
    registerPane(0, fakePane({ markedPaths: () => marked }));
    runAction(getAction('commands.vscode')!);
    await vi.waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith('open_in_vscode', { paths: marked }),
    );
  });

  it('opens the administrator terminal at the active folder with the preference', async () => {
    ui.terminal = 'cmd';
    runAction(getAction('commands.adminPrompt')!);
    await vi.waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith('open_admin_terminal', {
        cwd: 'C:\\work dir',
        program: 'cmd',
      }),
    );
    expect(dialogs.current).toBeNull();
  });

  it('is quiet when the confirmation or UAC prompt is cancelled', async () => {
    invokeMock.mockRejectedValue({ code: 'cancelled', message: 'canceled' });
    runAction(getAction('commands.adminPrompt')!);
    await vi.waitFor(() => expect(invokeMock).toHaveBeenCalled());
    await new Promise((r) => setTimeout(r, 0));
    expect(dialogs.current).toBeNull();
  });

  it('says so when VS Code is not installed', async () => {
    invokeMock.mockRejectedValue({
      code: 'notFound',
      message: 'Visual Studio Code is not installed',
    });
    runAction(getAction('commands.vscode')!);
    await vi.waitFor(() =>
      expect(dialogs.current).toMatchObject({
        kind: 'error',
        title: 'Open in VS Code',
        message: 'Visual Studio Code is not installed',
      }),
    );
  });

  it('is unavailable inside archives and other virtual locations', () => {
    registerPane(0, fakePane({ path: 'C:\\a.zip\\sub', virtualLocation: true }));
    for (const id of IDS) {
      expect(isEnabled(getAction(id)!), id).toBe(false);
      expect(runAction(getAction(id)!), id).toBe(false);
    }
    expect(invokeMock).not.toHaveBeenCalled();
  });
});
