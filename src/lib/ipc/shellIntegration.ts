/**
 * FER-604: Ferrum as the default file manager. Typed wrappers over the Rust
 * `shell_integration` commands (see src-tauri/src/shell_integration/mod.rs).
 */
import { invoke } from '@tauri-apps/api/core';
import { isInTauri } from './tauri';
import { isPortablePath } from './portable';

/** `off`: Explorer opens folders. `on`: Ferrum does. `partial`: ours in part or another exe. */
export type ShellIntegrationStatus = 'off' | 'on' | 'partial';

export interface ShellOpenRequest {
  path: string;
  kind: 'folder' | 'reveal';
}

/** Emitted when requests are waiting; pull them with {@link takePendingOpens}. */
export const SHELL_OPEN_EVENT = 'shell://open';

function asStatus(raw: unknown): ShellIntegrationStatus {
  return raw === 'on' || raw === 'partial' ? raw : 'off';
}

export async function shellIntegrationStatus(): Promise<ShellIntegrationStatus> {
  if (!isInTauri()) return 'off';
  try {
    return asStatus(await invoke('shell_integration_status'));
  } catch {
    return 'off';
  }
}

/** Throws the backend's message when the registry could not be changed. */
export async function setShellIntegration(enabled: boolean): Promise<ShellIntegrationStatus> {
  return asStatus(await invoke('shell_integration_set', { enabled }));
}

export async function takePendingOpens(): Promise<ShellOpenRequest[]> {
  if (!isInTauri()) return [];
  try {
    const raw = await invoke('shell_take_pending_opens');
    if (!Array.isArray(raw)) return [];
    return raw.filter(
      (r): r is ShellOpenRequest =>
        typeof r === 'object' &&
        r !== null &&
        typeof (r as ShellOpenRequest).path === 'string' &&
        ((r as ShellOpenRequest).kind === 'folder' || (r as ShellOpenRequest).kind === 'reveal'),
    );
  } catch {
    return [];
  }
}

export function reportPaneFolders(folders: string[]): void {
  if (!isInTauri()) return;
  // FER-605: a device folder is not a shell folder.
  const onDisk = folders.filter((f) => !isPortablePath(f));
  void invoke('shell_report_pane_folders', { folders: onDisk }).catch(() => {});
}
