import { beforeEach, describe, expect, it, vi } from 'vitest';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke }));
vi.mock('./tauri', () => ({ isInTauri: () => true }));

import { portableDevices, portableIds, portableList, portableOpen, withPortable } from './portable';
import { crumbsOf } from '../crumbs';
import { parentOf, rootOf } from '../format';
import { actions, isEnabled } from '../actions';
import { registerPane, type PaneApi } from '../stores/panesRegistry.svelte';
import { dialogs } from '../stores/dialogStore.svelte';
import { ui } from '../uiState.svelte';

const ROOT = 'mtp:\\\\d0123';
const DIR = `${ROOT}\\Internal storage\\DCIM`;
const PHOTO = `${DIR}\\a.jpg`;

function answer(command: string): unknown {
  if (command === 'portable_devices') return [{ id: 'd0123', name: 'My phone', path: ROOT }];
  if (command === 'portable_list') return [{ id: 'o7', name: 'a.jpg', path: PHOTO }];
  if (command === 'portable_plan_copy_from' || command === 'portable_plan_copy_to') {
    return { totalFiles: 1, totalBytes: 2, conflicts: [] };
  }
  return true;
}

function pane(path: string, devicePane: boolean): PaneApi {
  return {
    path,
    devicePane,
    selectedPaths: () => [path],
    cursorEntry: () => undefined,
    refresh: () => {},
    newTab: () => {},
    closeCurrentTab: () => {},
    goUp: () => {},
    openCursorEntry: () => {},
  };
}

const enabled = (id: string) => isEnabled(actions.find((a) => a.id === id)!);

beforeEach(() => {
  invoke.mockReset();
  invoke.mockImplementation((command: string) => Promise.resolve(answer(command)));
  dialogs.close();
});

describe('device locations', () => {
  it('has a parent chain that ends at the device', async () => {
    await portableDevices();
    expect(parentOf(DIR)).toBe(`${ROOT}\\Internal storage\\`);
    expect(parentOf(ROOT)).toBe('');
    expect(parentOf(`${ROOT}\\`)).toBe('');
    expect(rootOf(DIR)).toBe(ROOT);
    expect(crumbsOf(DIR)).toEqual([
      { label: 'My phone', path: ROOT },
      { label: 'Internal storage', path: `${ROOT}\\Internal storage` },
      { label: 'DCIM', path: DIR },
    ]);
  });

  it('lists through portable_list and leaves disk paths to the pane fetcher', async () => {
    const inner = vi.fn().mockResolvedValue([]);
    const fetcher = withPortable(inner);
    await fetcher('C:\\x');
    expect(inner).toHaveBeenCalledWith('C:\\x');
    expect(invoke).not.toHaveBeenCalled();
    await fetcher(DIR);
    expect(inner).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith('portable_list', expect.objectContaining({ path: DIR }));
  });

  it('copies and opens by the opaque id of a listed row', async () => {
    await portableList(DIR);
    expect(portableIds([PHOTO])).toEqual(['o7']);
    expect(() => portableIds([`${DIR}\\unknown`])).toThrow();
    await portableOpen(PHOTO);
    expect(invoke).toHaveBeenCalledWith('portable_open', expect.objectContaining({ id: 'o7' }));
  });
});

describe('commands while a pane shows a device', () => {
  const WRITES = [
    'file.rename',
    'file.move',
    'file.delete',
    'file.delete.permanent',
    'file.mkdir',
    'file.newfile',
    'file.clipCut',
    'file.clipCopy',
    'file.clipPaste',
    'file.multiRename',
    'file.pack',
    'file.unpack',
    'commands.synchronize',
  ];

  it('disables every write while the device pane is active', () => {
    ui.activePane = 0;
    const off = [registerPane(0, pane(DIR, true)), registerPane(1, pane('C:\\t', false))];
    for (const id of WRITES) expect(enabled(id), id).toBe(false);
    expect(enabled('file.copy')).toBe(true);
    off.forEach((f) => f());
  });

  it('keeps only copy of the two-pane commands when the other pane is a device', () => {
    ui.activePane = 0;
    const off = [registerPane(0, pane('C:\\t', false)), registerPane(1, pane(DIR, true))];
    for (const id of ['file.move', 'file.pack', 'file.unpack', 'commands.synchronize']) {
      expect(enabled(id), id).toBe(false);
    }
    expect(enabled('file.copy')).toBe(true);
    expect(enabled('file.delete')).toBe(true);
    off.forEach((f) => f());
  });
});

describe('transfers', () => {
  it('plans a copy from and to a device with the portable commands', async () => {
    await portableList(DIR);
    await dialogs.beginTransferTo('copy', [PHOTO], 'C:\\t');
    expect(dialogs.current).toMatchObject({ kind: 'copy', portable: 'toDisk' });
    await dialogs.beginTransferTo('copy', ['C:\\t\\b.txt'], DIR);
    expect(dialogs.current).toMatchObject({ kind: 'copy', portable: 'toDevice' });
    const commands = invoke.mock.calls.map((c) => c[0]);
    expect(commands).not.toContain('plan_copy');
  });

  it('refuses move and device to device', async () => {
    for (const [kind, paths, target] of [
      ['move', [PHOTO], 'C:\\t'],
      ['move', ['C:\\t\\b.txt'], DIR],
      ['copy', [PHOTO], `${ROOT}\\Internal storage`],
    ] as const) {
      await dialogs.beginTransferTo(kind, [...paths], target);
      expect(dialogs.current?.kind, `${kind} to ${target}`).toBe('error');
    }
    expect(invoke).not.toHaveBeenCalled();
  });
});
