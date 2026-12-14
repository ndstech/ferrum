import { beforeEach, describe, expect, it, vi } from 'vitest';

const core = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...a: unknown[]) => core.invoke(...a) }));
vi.mock('./tauri', () => ({ isInTauri: () => true }));

import { listPlaces } from './places';

beforeEach(() => {
  core.invoke.mockReset();
});

describe('listPlaces', () => {
  it('keeps well-formed entries and drops malformed ones', async () => {
    core.invoke.mockResolvedValue({
      onedrive: [{ label: 'OneDrive', path: 'C:\\o' }, { label: 1, path: 'x' }, null],
      wsl: [
        { label: 'Ubuntu', path: '\\\\wsl.localhost\\Ubuntu\\' },
        { label: '', path: 'p' },
      ],
    });
    const p = await listPlaces();
    expect(p.onedrive).toEqual([{ label: 'OneDrive', path: 'C:\\o' }]);
    expect(p.wsl).toHaveLength(1);
  });

  it('resolves empty groups when the command fails', async () => {
    core.invoke.mockImplementation(() => {
      throw new Error('boom');
    });
    const p = await listPlaces();
    expect(p).toEqual({ onedrive: [], wsl: [] });
  });

  it('resolves empty groups for a malformed answer', async () => {
    core.invoke.mockResolvedValue(null);
    expect(await listPlaces()).toEqual({ onedrive: [], wsl: [] });
  });
});
