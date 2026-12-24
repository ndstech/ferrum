/** FER-585: wording for what a delete job did (dialog text, dock summary, retry list). */
import type { DeleteJobResult, DeleteProgress } from './ipc/deleteJobs';
import { formatSize } from './format';
import { baseName } from './stores/jobsStore.svelte';
import { t } from './i18n/index.svelte';

function names(paths: string[], max = 3): string {
  const shown = paths.slice(0, max).map(baseName).join(', ');
  return paths.length > max ? `${shown} …` : shown;
}

/** True when the job did not finish cleanly: something failed, was left partly deleted or untouched. */
export function deleteHasProblems(r: DeleteJobResult): boolean {
  return (
    r.cancelled || r.partial.length > 0 || r.notProcessed.length > 0 || r.report.failed.length > 0
  );
}

/** Something on disk changed (a view or a scan is stale). */
export function deleteChangedDisk(r: DeleteJobResult): boolean {
  return r.report.deleted > 0 || r.partial.length > 0;
}

/** The paths that still exist because the job was cancelled: a retry continues with these. */
export function deleteRemaining(r: DeleteJobResult): string[] {
  return [...new Set([...r.partial, ...r.notProcessed])];
}

/** FER-600: the requested paths that are really gone (not failed, partly deleted or untouched). */
export function deleteDone(paths: string[], r: DeleteJobResult): string[] {
  const keep = new Set([...r.report.failed.map((f) => f.path), ...deleteRemaining(r)]);
  return paths.filter((p) => !keep.has(p));
}

/** Dialog text for a job that did not end cleanly. Empty when everything was deleted. */
export function deleteProblemText(r: DeleteJobResult): string {
  const parts: string[] = [];
  const { requested, deleted, failed } = r.report;
  if (r.cancelled) parts.push(t('delete.cancelledText', { deleted, requested }));
  // A folder that failed in the middle already says so in its failure text.
  const failedPaths = new Set(failed.map((f) => f.path));
  const partial = r.partial.filter((p) => !failedPaths.has(p));
  if (partial.length > 0) {
    parts.push(t('delete.partial', { count: partial.length, names: names(partial) }));
  }
  if (r.notProcessed.length > 0) {
    parts.push(t('delete.untouched', { count: r.notProcessed.length }));
  }
  if (failed.length > 0) {
    parts.push(
      t('delete.failedText', {
        failed: failed.length,
        requested,
        messages: failed.map((f) => f.message).join('; '),
      }),
    );
  }
  return parts.join(' ');
}

/** One-line outcome for the dock / toast. */
export function deleteSummary(r: DeleteJobResult): string {
  const { requested, deleted, failed } = r.report;
  if (r.cancelled) {
    return r.partial.length > 0
      ? t('delete.summary.cancelledPartial', { deleted, requested, partial: r.partial.length })
      : t('delete.summary.cancelled', { deleted, requested });
  }
  if (failed.length > 0) {
    return t('delete.summary.failed', { failed: failed.length, requested });
  }
  return t('delete.summary.done', { deleted });
}

export function deleteOutcome(r: DeleteJobResult): 'done' | 'failed' | 'canceled' {
  if (r.cancelled) return 'canceled';
  return r.report.failed.length > 0 ? 'failed' : 'done';
}

/**
 * FER-586: what a running delete removed so far, inside folders included ("1,204 entries removed,
 * 3.40 MB"); empty before the first entry. A permanent delete moves this per entry, so one big
 * folder shows progress even while the item count stays at 0 / 1.
 */
export function deleteProgressDetail(p: DeleteProgress): string {
  if (p.entries <= 0) return '';
  const removed = t('delete.detail', {
    count: p.entries,
    entries: p.entries.toLocaleString('en-US'),
  });
  const size = p.bytes && p.bytes > 0 ? `, ${formatSize(p.bytes)}` : '';
  return `${removed}${size}`;
}
