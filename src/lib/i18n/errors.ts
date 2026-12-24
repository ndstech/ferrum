/**
 * FER-610: backend errors in the UI language. The `code` picks a translated lead-in and the
 * backend's detail message is kept as it is (English shows the detail alone, as before).
 */
import { FsError } from '../ipc/types';
import { t } from './index.svelte';

/** `String(e)` / `e.message` of anything thrown, with the FsError code translated. */
export function errorText(e: unknown): string {
  if (e instanceof FsError) return t(`error.${e.code}`, { detail: e.message });
  return e instanceof Error ? e.message : String(e);
}
