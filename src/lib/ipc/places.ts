/**
 * FER-603: OneDrive folders and WSL distros for the Places sidebar. Typed wrapper over the Rust
 * `list_places` command. The backend reads env and the registry only; it never touches
 * `\\wsl.localhost` while listing.
 */
import { invoke } from '@tauri-apps/api/core';
import { isInTauri } from './tauri';

export interface PlaceDto {
  label: string;
  path: string;
}

export interface PlacesDto {
  onedrive: PlaceDto[];
  wsl: PlaceDto[];
}

function asPlaces(raw: unknown): PlaceDto[] {
  if (!Array.isArray(raw)) return [];
  const out: PlaceDto[] = [];
  for (const r of raw) {
    if (typeof r !== 'object' || r === null) continue;
    const { label, path } = r as Record<string, unknown>;
    if (typeof label === 'string' && typeof path === 'string' && label && path) {
      out.push({ label, path });
    }
  }
  return out;
}

/** Resolves empty groups outside Tauri or on any failure. */
export async function listPlaces(): Promise<PlacesDto> {
  if (!isInTauri()) return { onedrive: [], wsl: [] };
  try {
    const raw = (await invoke('list_places')) as Record<string, unknown> | null;
    return { onedrive: asPlaces(raw?.onedrive), wsl: asPlaces(raw?.wsl) };
  } catch {
    return { onedrive: [], wsl: [] };
  }
}
