/**
 * FER-601: IPC for the Recycle Bin view. Entries are addressed by the opaque ids of `recycle_list`;
 * a path inside the bin never reaches or leaves the webview. The confirmation of a permanent delete
 * or an Empty happens in the UI before these are called.
 */
import { invoke } from '@tauri-apps/api/core';
import { FsError } from './types';
import { isInTauri } from './tauri';

export interface RecycleEntry {
  id: string;
  name: string;
  originalPath: string;
  /** Folder the item was deleted from. */
  originalDir: string;
  deletedMs: number;
  size: number;
  isDir: boolean;
}

export interface RecycleListing {
  entries: RecycleEntry[];
  /** Records the backend could not read. */
  unreadable: number;
}

export interface RecycleFailure {
  id: string;
  name: string;
  message: string;
}

export interface RestorePlan {
  conflicts: { id: string; destination: string }[];
  blocked: RecycleFailure[];
}

export interface RestoreReport {
  restored: number;
  renamed: number;
  skipped: number;
  failed: RecycleFailure[];
}

export type RestorePolicy = 'skip' | 'overwrite' | 'rename';

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (!isInTauri()) {
    throw new FsError({
      code: 'unsupported',
      message: 'The Recycle Bin requires the desktop app (not browser dev)',
    });
  }
  try {
    return await invoke<T>(command, args);
  } catch (e) {
    throw FsError.fromIPC(e);
  }
}

export const recycleList = () => call<RecycleListing>('recycle_list');

/** `targetDir` undefined = the original location. Changes nothing. */
export const recycleRestorePlan = (ids: string[], targetDir?: string) =>
  call<RestorePlan>('recycle_restore_plan', { ids, targetDir: targetDir ?? null });

/** `policy` applies to `conflictIds` only; any other collision is skipped. */
export const recycleRestore = (
  ids: string[],
  targetDir: string | undefined,
  policy: RestorePolicy,
  conflictIds: string[],
) =>
  call<RestoreReport>('recycle_restore', {
    ids,
    targetDir: targetDir ?? null,
    policy,
    conflictIds,
  });

export const recycleDelete = (ids: string[]) =>
  call<{ deleted: number; failed: RecycleFailure[] }>('recycle_delete', { ids });

export const recycleEmpty = () => call<void>('recycle_empty');
