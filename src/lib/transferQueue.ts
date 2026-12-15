/**
 * FER-611: the one place that decides whether a starting Copy or Move shows the operations
 * queue. Every path that enqueues a user-started transfer calls `revealQueueForTransfer()`
 * after the enqueue succeeded (App starts the ops store at launch), so the user can see the job is running.
 */
import { ops } from './stores/opsStore.svelte';
import { prefs } from './stores/prefsStore.svelte';

export function revealQueueForTransfer(): void {
  if (!prefs.fileOperations.openQueueOnTransfer) return;
  ops.openPanelPassive();
}
