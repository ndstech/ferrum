import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';

const ipc = vi.hoisted(() => ({
  recycleList: vi.fn(),
  recycleRestorePlan: vi.fn(),
  recycleRestore: vi.fn(),
  recycleDelete: vi.fn(),
  recycleEmpty: vi.fn(),
}));
vi.mock('../ipc/recycleBin', () => ipc);
const pane = vi.hoisted(() => ({ path: 'D:\\other' }));
vi.mock('../stores/panesRegistry.svelte', async (orig) => ({
  ...(await orig<typeof import('../stores/panesRegistry.svelte')>()),
  activePane: () => undefined,
  inactivePane: () => pane,
}));

import RecycleBinPage from './RecycleBinPage.svelte';
import Dialogs from './Dialogs.svelte';
import { dialogs } from '../stores/dialogStore.svelte';
import { resetModalDepth } from '../dialogKit';

const entry = (id: string, name: string, deletedMs: number) => ({
  id,
  name,
  originalDir: 'C:\\docs',
  originalPath: `C:\\docs\\${name}`,
  deletedMs,
  size: 5,
  isDir: false,
});

beforeEach(() => {
  resetModalDepth();
  dialogs.reset();
  for (const f of Object.values(ipc)) f.mockReset();
  ipc.recycleList.mockResolvedValue({
    entries: [entry('1', 'alpha.txt', 1000), entry('2', 'beta.txt', 2000)],
    unreadable: 0,
  });
  ipc.recycleRestorePlan.mockResolvedValue({ conflicts: [], blocked: [] });
  ipc.recycleRestore.mockResolvedValue({ restored: 1, renamed: 0, skipped: 0, failed: [] });
  ipc.recycleDelete.mockResolvedValue({ deleted: 1, failed: [] });
  ipc.recycleEmpty.mockResolvedValue(undefined);
});
afterEach(cleanup);

async function open() {
  render(RecycleBinPage);
  render(Dialogs);
  await waitFor(() => expect(screen.getByText('alpha.txt')).toBeTruthy());
}
const option = (name: string) => screen.getByText(name).closest('[role="option"]') as HTMLElement;
const list = () => screen.getByRole('listbox');
const names = () =>
  screen.getAllByRole('option').map((o) => o.querySelector('.name .text')?.textContent);
const button = (name: RegExp) => screen.getByRole('button', { name }) as HTMLButtonElement;
const confirmBox = () => screen.getByRole('dialog', { name: /Delete permanently|Empty/ });

describe('RecycleBinPage', () => {
  it('lists newest first, sorts by a column and filters', async () => {
    await open();
    expect(names()).toEqual(['beta.txt', 'alpha.txt']);
    await fireEvent.click(button(/Sort by Name/));
    expect(names()).toEqual(['alpha.txt', 'beta.txt']);
    await fireEvent.input(screen.getByRole('searchbox'), { target: { value: 'bet' } });
    expect(names()).toEqual(['beta.txt']);
  });

  it('restores the selection to its original location without asking when nothing collides', async () => {
    await open();
    expect(button(/^Restore$/).disabled).toBe(true);
    await fireEvent.click(option('alpha.txt'));
    await fireEvent.click(button(/^Restore$/));
    await waitFor(() =>
      expect(ipc.recycleRestore).toHaveBeenCalledWith(['1'], undefined, 'skip', []),
    );
    expect(ipc.recycleRestorePlan).toHaveBeenCalledWith(['1'], undefined);
    await waitFor(() => expect(ipc.recycleList).toHaveBeenCalledTimes(2));
  });

  it('asks Skip / Overwrite / Rename before restoring over a name', async () => {
    ipc.recycleRestorePlan.mockResolvedValue({
      conflicts: [{ id: '1', destination: 'C:\\docs\\alpha.txt' }],
      blocked: [],
    });
    await open();
    await fireEvent.click(option('alpha.txt'));
    await fireEvent.keyDown(list(), { key: 'Enter' });
    await waitFor(() => expect(screen.getByText('Restore conflicts')).toBeTruthy());
    expect(ipc.recycleRestore).not.toHaveBeenCalled();
    expect((screen.getByRole('radio', { name: /Skip/ }) as HTMLInputElement).checked).toBe(true);
    await fireEvent.click(screen.getByRole('radio', { name: /Rename/ }));
    const ask = screen.getByRole('dialog', { name: 'Restore conflicts' });
    await fireEvent.click(within(ask).getByRole('button', { name: /Res.*ore/ }));
    await waitFor(() =>
      expect(ipc.recycleRestore).toHaveBeenCalledWith(['1'], undefined, 'rename', ['1']),
    );
  });

  it('restores to a chosen folder, offering the other pane', async () => {
    await open();
    await fireEvent.click(option('alpha.txt'));
    await fireEvent.click(button(/Restore to/));
    const input = screen.getByRole('textbox', { name: 'Target folder' }) as HTMLInputElement;
    expect(input.value).toBe('D:\\other');
    await fireEvent.click(button(/Continue/));
    await waitFor(() =>
      expect(ipc.recycleRestore).toHaveBeenCalledWith(['1'], 'D:\\other', 'skip', []),
    );
  });

  it('deletes permanently only after the confirmation', async () => {
    await open();
    await fireEvent.click(option('alpha.txt'));
    await fireEvent.keyDown(list(), { key: 'Delete' });
    expect(ipc.recycleDelete).not.toHaveBeenCalled();
    await fireEvent.click(within(confirmBox()).getByRole('button', { name: 'Cancel' }));
    expect(ipc.recycleDelete).not.toHaveBeenCalled();
    await fireEvent.click(button(/^Delete permanently$/));
    await fireEvent.click(within(confirmBox()).getByRole('button', { name: 'Delete permanently' }));
    await waitFor(() => expect(ipc.recycleDelete).toHaveBeenCalledWith(['1']));
  });

  it('never deletes a row the filter hides', async () => {
    await open();
    await fireEvent.keyDown(list(), { key: 'a', ctrlKey: true });
    await fireEvent.input(screen.getByRole('searchbox'), { target: { value: 'beta' } });
    await fireEvent.click(button(/^Delete permanently$/));
    await fireEvent.click(within(confirmBox()).getByRole('button', { name: 'Delete permanently' }));
    await waitFor(() => expect(ipc.recycleDelete).toHaveBeenCalledWith(['2']));
  });

  it('empties the bin only after the confirmation', async () => {
    await open();
    await fireEvent.click(button(/Empty Recycle Bin/));
    expect(ipc.recycleEmpty).not.toHaveBeenCalled();
    await fireEvent.click(within(confirmBox()).getByRole('button', { name: 'Empty Recycle Bin' }));
    await waitFor(() => expect(ipc.recycleEmpty).toHaveBeenCalledTimes(1));
  });
});
