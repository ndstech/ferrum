/**
 * FER-605: IPC for portable devices (phones, cameras). A device folder is a location of the form
 * `mtp:\\<device>\<storage>\<folder>`; only the `portable_*` commands accept it, every other
 * command refuses it. Rows are addressed by the opaque ids of the listing.
 */
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { FsError, type FileEntry } from './types';
import { isInTauri } from './tauri';
import { t } from '../i18n/index.svelte';

const DEVICE_ROOT = /^mtp:\\\\([^\\]+)\\?$/i;
/** Rows remembered for copy and open; the map starts over beyond this. */
const MAX_ROW_IDS = 200_000;

export interface PortableDevice {
  id: string;
  name: string;
  path: string;
}

export interface CopyPlanDto {
  totalFiles: number;
  totalBytes: number;
  conflicts: { source: string; dest: string }[];
}

const deviceNames = new Map<string, string>();
const rowIds = new Map<string, string>();

export function isPortablePath(path: string): boolean {
  return /^mtp:/i.test(path);
}

/** `mtp:\\<device>` itself (no parent). */
export function isDeviceRoot(path: string): boolean {
  return DEVICE_ROOT.test(path);
}

export function deviceName(token: string): string {
  return deviceNames.get(token) ?? t('device.fallback');
}

/** Breadcrumbs of a device location. */
export function portableCrumbs(path: string): { label: string; path: string }[] {
  const parts = path.slice('mtp:\\\\'.length).split('\\').filter(Boolean);
  if (parts.length === 0) return [];
  let acc = `mtp:\\\\${parts[0]}`;
  const out = [{ label: deviceName(parts[0]), path: acc }];
  for (const part of parts.slice(1)) {
    acc = `${acc}\\${part}`;
    out.push({ label: part, path: acc });
  }
  return out;
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (!isInTauri()) {
    throw new FsError({
      code: 'unsupported',
      message: 'Portable devices require the desktop app (not browser dev)',
    });
  }
  try {
    return await invoke<T>(command, args);
  } catch (e) {
    throw FsError.fromIPC(e);
  }
}

export async function portableDevices(): Promise<PortableDevice[]> {
  const devices = await call<PortableDevice[]>('portable_devices');
  for (const d of devices) deviceNames.set(d.id, d.name);
  return devices;
}

let requestSeq = 0;
export const newPortableRequest = () => `portable-${Date.now().toString(36)}-${++requestSeq}`;

/** Stops a listing, plan or open that was started with this request id. */
export function portableCancel(requestId: string): void {
  void call('portable_cancel', { requestId }).catch(() => {});
}

/** What a device folder listing lost, by folder path. */
const notices = new Map<string, { skipped: number; truncated: boolean }>();

/** A short notice for a folder whose last listing was incomplete, else ''. */
export function portableNotice(path: string): string {
  const gap = notices.get(path);
  if (!gap) return '';
  const gaps: string[] = [];
  if (gap.skipped > 0) gaps.push(t('device.skipped', { count: gap.skipped }));
  if (gap.truncated) gaps.push(t('device.truncated'));
  return t('device.incomplete', { gaps: gaps.join('; ') });
}

interface Listing {
  entries: (FileEntry & { id: string })[];
  skipped: number;
  truncated: boolean;
}

export async function portableList(path: string, requestId?: string): Promise<FileEntry[]> {
  const listing = await call<Listing>('portable_list', { path, requestId: requestId ?? null });
  const rows = listing.entries;
  const { skipped, truncated } = listing;
  if (skipped > 0 || truncated) notices.set(path, { skipped, truncated });
  else notices.delete(path);
  if (rowIds.size + rows.length > MAX_ROW_IDS) rowIds.clear();
  for (const row of rows) rowIds.set(row.path, row.id);
  return rows;
}

/**
 * A pane fetcher that lists device folders through `portableList` and everything else through
 * `inner`. A newer listing of the same pane cancels the device listing still running.
 */
export function withPortable(
  inner: (path: string) => Promise<FileEntry[]>,
): (path: string) => Promise<FileEntry[]> {
  let running: string | null = null;
  return async (path) => {
    if (running !== null) portableCancel(running);
    running = null;
    if (!isPortablePath(path)) return inner(path);
    const id = (running = newPortableRequest());
    try {
      // A tab restored at startup may be listed before anyone asked for the device names.
      if (deviceNames.size === 0) await portableDevices().catch(() => []);
      return await portableList(path, id);
    } finally {
      if (running === id) running = null;
    }
  };
}

/** The opaque ids of listed rows. */
export function portableIds(paths: string[]): string[] {
  return paths.map((path) => {
    const id = rowIds.get(path);
    if (id === undefined) {
      throw new FsError({ code: 'notFound', message: t('device.retry') });
    }
    return id;
  });
}

export const portablePlanCopyFrom = (paths: string[], targetDir: string, requestId: string) =>
  call<CopyPlanDto>('portable_plan_copy_from', {
    ids: portableIds(paths),
    targetDir,
    requestId,
  });

export const portablePlanCopyTo = (sources: string[], target: string, requestId: string) =>
  call<CopyPlanDto>('portable_plan_copy_to', { sources, target, requestId });

/** `wholeFolder`: the paths are everything the folder shows, see the backend's `walk`. */
export const portableCopyFrom = (
  paths: string[],
  targetDir: string,
  policy: string,
  wholeFolder: boolean,
) =>
  call<string>('portable_enqueue_copy_from', {
    ids: portableIds(paths),
    targetDir,
    policy,
    wholeFolder,
  });

export const portableCopyTo = (sources: string[], target: string, policy: string) =>
  call<string>('portable_enqueue_copy_to', { sources, target, policy });

/** Copy to the temp folder and open; risky file types are confirmed by the backend. */
export async function portableOpen(path: string, requestId: string): Promise<boolean> {
  const [id] = portableIds([path]);
  return call<boolean>('portable_open', { id, requestId });
}

/** A device arrived or was removed. */
export async function onPortableChanged(handler: () => void): Promise<() => void> {
  if (!isInTauri()) return () => {};
  try {
    return await listen('portable://changed', handler);
  } catch {
    return () => {};
  }
}
