import { beforeEach, describe, expect, it, vi } from 'vitest';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke }));
vi.mock('./tauri', () => ({ isInTauri: () => true }));

import {
  portableDevices,
  portableIds,
  portableList,
  portableNotice,
  portableOpen,
  withPortable,
} from './portable';
import { setLocale } from '../i18n/index.svelte';
import { crumbsOf } from '../crumbs';
import { parentOf, rootOf } from '../format';
import { actions, isEnabled } from '../actions';
import { registerPane, type PaneApi } from '../stores/panesRegistry.svelte';
import { dialogs } from '../stores/dialogStore.svelte';
import { ui } from '../uiState.svelte';

const ROOT = 'mtp:\\\\d0123';
const DIR = `${ROOT}\\Internal storage\\DCIM`;
const PHOTO = `${DIR}\\a.jpg`;
const ZIP = `${DIR}\\b.zip`;
let lost = 0;

function answer(command: string): unknown {
  if (command === 'portable_devices') return [{ id: 'd0123', name: 'My phone', path: ROOT }];
  if (command === 'portable_list') {
    return {
      entries: [
        { id: 'o7', name: 'a.jpg', path: PHOTO, isDir: false },
        { id: 'o8', name: 'b.zip', path: ZIP, isDir: false },
      ],
      skipped: lost,
      truncated: false,
    };
  }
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
  lost = 0;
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
    await portableOpen(PHOTO, 'r1');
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

describe('open from a device pane (H1)', () => {
  const open = () => actions.find((a) => a.id === 'file.open')!;

  it('goes through the pane, never open_external, also for an archive', async () => {
    await portableList(DIR);
    ui.activePane = 0;
    for (const path of [PHOTO, ZIP]) {
      const openCursorEntry = vi.fn();
      const name = path.slice(DIR.length + 1);
      const off = registerPane(0, {
        ...pane(DIR, true),
        cursorEntry: () => ({ name, path, isDir: false }),
        openCursorEntry,
      });
      expect((open().label as () => string)()).toBe('Open with associated application');
      open().run!();
      expect(openCursorEntry, name).toHaveBeenCalledTimes(1);
      off();
    }
    expect(invoke.mock.calls.map((c) => c[0])).not.toContain('open_external');
  });
});

describe('incomplete listings and cancelling (H2, L6)', () => {
  it('keeps a notice until a complete listing', async () => {
    lost = 2;
    await portableList(DIR);
    expect(portableNotice(DIR)).toContain('2 items');
    lost = 0;
    await portableList(DIR);
    expect(portableNotice(DIR)).toBe('');
  });

  it('cancels planning from the dialog and drops the result', async () => {
    await portableList(DIR);
    let finish: (plan: unknown) => void = () => {};
    invoke.mockImplementation((command: string) =>
      command === 'portable_plan_copy_from'
        ? new Promise((resolve) => (finish = resolve))
        : Promise.resolve(answer(command)),
    );
    const flow = dialogs.beginTransferTo('copy', [PHOTO], 'C:\\t');
    expect(dialogs.current?.kind).toBe('deviceBusy');
    dialogs.close();
    finish({ totalFiles: 1, totalBytes: 2, conflicts: [] });
    await flow;
    expect(dialogs.current).toBeNull();
    const plan = invoke.mock.calls.find((c) => c[0] === 'portable_plan_copy_from')!;
    expect(invoke).toHaveBeenCalledWith('portable_cancel', { requestId: plan[1].requestId });
  });
});

describe('whether the whole device folder is copied (N2a)', () => {
  it('says so only for marked rows that cover the folder', async () => {
    await portableList(DIR);
    ui.activePane = 0;
    const rows = [PHOTO, ZIP].map((path) => ({
      name: path,
      path,
      isDir: false,
      size: 1,
      modifiedMs: 0,
    }));
    for (const [marked, paths, whole] of [
      [[PHOTO, ZIP], [PHOTO, ZIP], true],
      [[PHOTO], [PHOTO], false],
      [[], [PHOTO], false],
    ] as const) {
      const off = registerPane(0, {
        ...pane(DIR, true),
        markedPaths: () => [...marked],
        visibleEntries: () => rows,
      });
      dialogs.close();
      await dialogs.beginTransferTo('copy', [...paths], 'C:\\t');
      expect(dialogs.current, String(marked)).toMatchObject({ wholeFolder: whole });
      off();
    }
  });
});

describe('device texts follow the language (FER-610)', () => {
  it('translates the incomplete-listing notice when it is read', async () => {
    setLocale('en');
    lost = 1;
    await portableList(DIR);
    expect(portableNotice(DIR)).toContain('Incomplete list: 1 item on the device');
    setLocale('id');
    expect(portableNotice(DIR)).toContain('Daftar tidak lengkap: 1 item di perangkat');
    setLocale('en');
    lost = 0;
  });
});
