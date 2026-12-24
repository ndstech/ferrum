/**
 * FER-609: signed in-app update. Typed wrappers over the Rust `app_update_*` commands; none takes
 * a URL, version or key. Release notes are untrusted text.
 */
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { isInTauri } from './tauri';
import { FsError } from './types';

/** Emitted to the main window when the daily check finds a newer version. */
export const UPDATE_AVAILABLE_EVENT = 'app-update://available';

export interface UpdateOffer {
  version: string;
  notes: string;
}

export interface UpdateStatus {
  /** False = no update key in this build: the feature is hidden. */
  available: boolean;
  currentVersion: string;
  offer: UpdateOffer | null;
}

const UNAVAILABLE: UpdateStatus = { available: false, currentVersion: '', offer: null };

export function asOffer(raw: unknown): UpdateOffer | null {
  if (typeof raw !== 'object' || raw === null) return null;
  const { version, notes } = raw as { version?: unknown; notes?: unknown };
  if (typeof version !== 'string' || !version) return null;
  return { version, notes: typeof notes === 'string' ? notes : '' };
}

export async function updateStatus(): Promise<UpdateStatus> {
  if (!isInTauri()) return UNAVAILABLE;
  try {
    const raw = await invoke<Partial<UpdateStatus> | undefined>('app_update_status');
    if (raw?.available !== true) return UNAVAILABLE;
    return {
      available: true,
      currentVersion: typeof raw.currentVersion === 'string' ? raw.currentVersion : '',
      offer: asOffer(raw.offer),
    };
  } catch {
    return UNAVAILABLE;
  }
}

export async function checkForUpdate(): Promise<UpdateOffer | null> {
  try {
    return asOffer(await invoke('app_update_check'));
  } catch (e) {
    throw FsError.fromIPC(e);
  }
}

/** Downloads, verifies and starts the installer. On success Ferrum closes. */
export async function installUpdate(): Promise<void> {
  try {
    await invoke('app_update_install');
  } catch (e) {
    throw FsError.fromIPC(e);
  }
}

export async function listenUpdateAvailable(
  onOffer: (offer: UpdateOffer) => void,
): Promise<() => void> {
  if (!isInTauri()) return () => {};
  return listen(UPDATE_AVAILABLE_EVENT, (e) => {
    const offer = asOffer(e.payload);
    if (offer) onOffer(offer);
  });
}
