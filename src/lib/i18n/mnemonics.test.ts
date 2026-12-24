/** FER-610: the `&` access letters stay unique in each menu and dialog, in both languages. */
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render } from '@testing-library/svelte';
import { tick } from 'svelte';

vi.mock('../ipc/archive', async (original) => ({
  ...(await original<typeof import('../ipc/archive')>()),
  archiveRarToolProbe: vi.fn(async () => ({ ok: true })),
}));

import Dialogs from '../components/Dialogs.svelte';
import SettingsDialog from '../components/SettingsDialog.svelte';
import { dialogs } from '../stores/dialogStore.svelte';
import { duplicateMnemonics, mnemonicKey, resetModalDepth } from '../dialogKit';
import { menuGroups } from '../actions';
import { LOCALES, setLocale, t, type MessageKey } from './index.svelte';

afterEach(() => {
  dialogs.close();
  cleanup();
  resetModalDepth();
  setLocale('en');
});

const modal = () => document.querySelector<HTMLElement>('[role="dialog"]')!;
const duplicates = (letters: string[]) => letters.filter((k, i) => letters.indexOf(k) !== i);

const kinds = [
  { kind: 'mkdir', parent: 'C:/x' },
  { kind: 'newfile', parent: 'C:/x' },
  { kind: 'rename', path: 'C:/x/a', original: 'a' },
  { kind: 'password', archivePath: 'C:/x/a.zip', retry: () => Promise.resolve() },
  { kind: 'selectGroup', parent: 'C:/x', unselect: false },
  { kind: 'selectGroup', parent: 'C:/x', unselect: true },
  { kind: 'saveSelection', parent: 'C:/x', names: ['a'] },
  { kind: 'loadSelection', parent: 'C:/x' },
  { kind: 'showFilter', parent: 'C:/x' },
  { kind: 'comment', path: 'C:/x/a', name: 'a', initial: '' },
  { kind: 'quitConfirm', operations: 1 },
  { kind: 'restoreTarget', count: 2, initial: 'C:/x', run: () => {} },
  {
    kind: 'extractConflicts',
    target: 'C:/x',
    conflicts: [{ memberPath: 'a', destinationPath: 'C:/x/a' }],
    run: () => {},
  },
  { kind: 'pack', paths: ['C:/x/a'], target: 'D:/a.7z', format: 'sevenz' },
  {
    kind: 'copy',
    paths: ['C:/x/a'],
    target: 'D:/t',
    totalFiles: 1,
    totalBytes: 1,
    conflicts: [{ dest: 'D:/t/a' }],
  },
  {
    kind: 'move',
    paths: ['C:/x/a'],
    target: 'D:/t',
    totalFiles: 1,
    totalBytes: 1,
    conflicts: [{ dest: 'D:/t/a' }],
  },
  { kind: 'delete', paths: ['C:/x/a'], permanent: false },
  {
    kind: 'fastScanOffer',
    purpose: 'diskUsage',
    volume: 'C',
    root: 'C:/',
    fastAvailable: true,
    indexAvailable: true,
    choose: () => {},
  },
];

describe.each(LOCALES)('access letters (%s)', (locale) => {
  it('menu bar: unique, and not an Alt shortcut of the app', () => {
    setLocale(locale);
    const letters = menuGroups.map((g) => mnemonicKey(t(`menu.${g.label}` as MessageKey))!);
    expect(letters.every(Boolean)).toBe(true);
    expect(duplicates(letters)).toEqual([]);
    expect(letters.filter((k) => k === 'd' || k === 'b')).toEqual([]);
  });

  it('settings: unique', () => {
    setLocale(locale);
    render(SettingsDialog, { onclose: () => {} });
    expect(modal().querySelectorAll('[data-mnemonic]').length).toBeGreaterThan(5);
    expect(duplicateMnemonics(modal())).toEqual([]);
  });

  it('recycle bin toolbar: unique', () => {
    setLocale(locale);
    const keys = ['restore', 'restoreTo', 'delete', 'refresh', 'empty'] as const;
    const letters = keys.map((k) => mnemonicKey(t(`recycle.${k}`))!);
    expect(duplicates(letters)).toEqual([]);
  });

  it('properties and queue buttons: unique per stage', () => {
    setLocale(locale);
    const stages: MessageKey[][] = [
      ['props.readOnlyBox', 'props.hiddenBox', 'props.reviewButton'],
      ['props.back', 'props.apply'],
      ['queue.clear'],
    ];
    for (const keys of stages) {
      const letters = keys.map((k) => mnemonicKey(t(k))!);
      expect(letters.every(Boolean)).toBe(true);
      expect(duplicates(letters)).toEqual([]);
    }
  });

  it.each(kinds)('$kind dialog: unique', async (dialog) => {
    setLocale(locale);
    render(Dialogs);
    dialogs.open(dialog as never);
    await tick();
    expect(duplicateMnemonics(modal())).toEqual([]);
  });
});
