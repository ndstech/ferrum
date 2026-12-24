import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';

const ipc = vi.hoisted(() => ({ listPlaces: vi.fn() }));
vi.mock('../ipc/places', () => ipc);
vi.mock('../ipc/tauri', async (orig) => ({
  ...(await orig<typeof import('../ipc/tauri')>()),
  isInTauri: () => true,
}));
const pane = vi.hoisted(() => ({
  path: 'C:\\',
  openPath: vi.fn(),
  focusList: vi.fn(),
}));
vi.mock('../stores/panesRegistry.svelte', () => ({ activePane: () => pane }));

import ExtraPlacesSection from './ExtraPlacesSection.svelte';
import { ui } from '../uiState.svelte';

const PLACES = {
  onedrive: [
    { label: 'OneDrive', path: 'C:\\Users\\a\\OneDrive' },
    { label: 'OneDrive - Contoso', path: 'C:\\Users\\a\\OneDrive - Contoso' },
  ],
  wsl: [{ label: 'Ubuntu', path: '\\\\wsl.localhost\\Ubuntu\\' }],
};

beforeEach(() => {
  ui.showOneDrivePlace = true;
  ui.showLinuxPlace = true;
  pane.path = 'C:\\';
  pane.openPath.mockClear();
  ipc.listPlaces.mockReset();
  ipc.listPlaces.mockResolvedValue(PLACES);
});

describe('ExtraPlacesSection', () => {
  it('renders OneDrive and Linux groups and opens an entry in the active pane', async () => {
    render(ExtraPlacesSection);
    await waitFor(() => expect(screen.getByText('Ubuntu')).toBeTruthy());
    expect(screen.getByRole('group', { name: 'OneDrive' })).toBeTruthy();
    expect(screen.getByRole('group', { name: 'Linux' })).toBeTruthy();
    expect(screen.getByText('OneDrive - Contoso')).toBeTruthy();
    await fireEvent.click(screen.getByText('Ubuntu'));
    expect(pane.openPath).toHaveBeenCalledWith('\\\\wsl.localhost\\Ubuntu\\');
    expect(pane.focusList).toHaveBeenCalled();
  });

  it('hides each group by its setting', async () => {
    ui.showLinuxPlace = false;
    render(ExtraPlacesSection);
    await waitFor(() => expect(screen.getByText('OneDrive - Contoso')).toBeTruthy());
    expect(screen.queryByText('Ubuntu')).toBeNull();
    expect(screen.queryByRole('group', { name: 'Linux' })).toBeNull();
    ui.showOneDrivePlace = false;
    await waitFor(() => expect(screen.queryByRole('group', { name: 'OneDrive' })).toBeNull());
  });

  it('always offers the Recycle Bin', async () => {
    ui.recycleBinOpen = false;
    render(ExtraPlacesSection);
    await fireEvent.click(screen.getByRole('button', { name: 'Recycle Bin' }));
    expect(ui.recycleBinOpen).toBe(true);
    ui.recycleBinOpen = false;
  });

  it('renders no group when there are no entries', async () => {
    ipc.listPlaces.mockResolvedValue({ onedrive: [], wsl: [] });
    render(ExtraPlacesSection);
    await waitFor(() => expect(ipc.listPlaces).toHaveBeenCalled());
    expect(screen.queryByRole('group')).toBeNull();
  });

  it('marks the entry that contains the current pane path as current', async () => {
    pane.path = '\\\\wsl.localhost\\Ubuntu\\';
    render(ExtraPlacesSection);
    await waitFor(() => expect(screen.getByText('Ubuntu')).toBeTruthy());
    expect(screen.getByText('Ubuntu').closest('button')?.getAttribute('aria-current')).toBe('true');
  });
});
