/** Image viewer "E": open an image in the user's Jepret (`open_in_image_editor`, see image_editor.rs). */
import { invoke } from '@tauri-apps/api/core';
import { FsError } from './types';
import { isInTauri } from './tauri';

/** Resolves once the editor is started (not when it closes). Rejects with an FsError. */
export async function openInImageEditor(path: string): Promise<void> {
  if (!isInTauri()) {
    throw new FsError({
      code: 'unsupported',
      message: 'Editing an image requires the desktop app (not browser dev)',
    });
  }
  try {
    await invoke<void>('open_in_image_editor', { path });
  } catch (e) {
    throw FsError.fromIPC(e);
  }
}
