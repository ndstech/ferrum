<script lang="ts">
  import { createEntry, enqueueCopy, enqueueMove, renameEntry } from '../ipc/mutations';
  import { portableCopyFrom, portableCopyTo } from '../ipc/portable';
  import { clipboardFinishCut } from '../ipc/clipboardFiles';
  import {
    deleteCancel,
    newDeleteRequestId,
    runDelete,
    type DeleteProgress,
  } from '../ipc/deleteJobs';
  import {
    deleteChangedDisk,
    deleteDone,
    deleteHasProblems,
    deleteOutcome,
    deleteProblemText,
    deleteProgressDetail,
    deleteRemaining,
    deleteSummary,
  } from '../deleteResult';
  import { toast } from '../stores/toastStore.svelte';
  import { ops } from '../stores/opsStore.svelte';
  import { revealQueueForTransfer } from '../transferQueue';
  import { baseName, jobs, type Job } from '../stores/jobsStore.svelte';
  import { tick, untrack } from 'svelte';
  import { formatLabel, runPack, type PackFormat } from '../packService';
  import { dialog, roving } from '../dialogKit';
  import Mnemonic from './Mnemonic.svelte';
  import { t, type MessageKey } from '../i18n/index.svelte';
  import { errorText } from '../i18n/errors';
  import { loadSelectionFile, saveSelectionFile } from '../ipc/selectionFile';
  import { FsError } from '../ipc/types';
  import { isCancelledError } from '../ipc/archiveErrors';
  import { archiveRarToolProbe, type ArchiveCompressionLevel } from '../ipc/archive';
  import { isMostlyText } from '../packSuggest';
  import {
    dialogs,
    sanitizeMemberPath,
    type ArchiveTestOutcome,
  } from '../stores/dialogStore.svelte';
  import { activePane, refreshPanesMatching } from '../stores/panesRegistry.svelte';
  import {
    applySavedSelection,
    matchMasks,
    parseSelectionFile,
    selectMatching,
  } from '../markSelection';
  import { ui } from '../uiState.svelte';
  import { prefs } from '../stores/prefsStore.svelte';
  import { requiresDeleteConfirmation } from '../ipc/prefs';
  import { viewState } from '../stores/viewStateStore.svelte';
  import { comments } from '../stores/commentStore.svelte';
  import { cancelAllAndQuit } from '../quit';
  // DSK-06.3: completed mutations mark a touching Disk usage scan stale —
  // observation only; the flows themselves are unchanged.
  import { noteScopeMutation, recordQueuedMove } from '../diskUsage/invalidation';
  import { activity } from '../stores/activityStore.svelte';
  import { recentStore } from '../stores/recentStore.svelte';
  import { shellOpen } from '../ipc/activity';

  /** Access letters of the Pack format radios: Alt+Z / Alt+7 / Alt+R. */
  const PACK_FORMAT_MNEMONIC: Record<PackFormat, string> = {
    zip: `&${formatLabel('zip')}`,
    sevenz: `&${formatLabel('sevenz')}`,
    rar: `&${formatLabel('rar')}`,
  };

  let name = $state('');
  let permanent = $state(false);
  let password = $state('');
  let policy = $state<'ask' | 'skip' | 'overwrite' | 'overwriteOlder' | 'rename'>('ask');
  // FER-368: whole-batch decision for the extractConflicts dialog. 'skip' is
  // the safe default re-applied on every dialog open (D21 one-ask).
  let extractPolicy = $state<'skip' | 'overwrite' | 'rename'>('skip');
  let packLevel = $state<ArchiveCompressionLevel>('normal');
  // FER-579: true once the user picked a level themselves; the text suggestion then never overrides it.
  let packLevelTouched = $state(false);
  let packFormat = $state<PackFormat>('zip');
  let packTarget = $state<string>('');
  let rarAvailable = $state(false);
  /** FER-579: "Ultra (text)" (7z PPMd) is offered for 7z only. */
  const packLevelChoices = $derived<[string, MessageKey][]>([
    ['store', 'dialog.pack.level.store'],
    ['fast', 'dialog.pack.level.fast'],
    ['normal', 'dialog.pack.level.normal'],
    ['max', 'dialog.pack.level.max'],
    ...(packFormat === 'sevenz'
      ? [['ultra-text', 'dialog.pack.level.ultraText'] as [string, MessageKey]]
      : []),
  ]);
  const packFormats = $derived<PackFormat[]>(
    rarAvailable ? ['zip', 'sevenz', 'rar'] : ['zip', 'sevenz'],
  );
  // FER-510: true while the WinRAR probe is still running — the RAR option must never show
  // before the probe finished, even when the dialog opens directly with format 'rar'.
  let rarProbing = $state(false);

  // FER-585: the delete this dialog confirmed. The job is a jobsStore entry; the dialog shows its
  // progress only when it runs longer than DELETE_PROGRESS_DELAY_MS (a small delete never flashes).
  const DELETE_PROGRESS_DELAY_MS = 300;
  let delJob = $state<Job | null>(null);
  let delProgress = $state<DeleteProgress | null>(null);
  let delShowProgress = $state(false);

  /** The target path for format `fmt`: swap (or append) the archive extension. */
  function withArchiveExt(current: string, fmt: PackFormat): string {
    const newExt = fmt === 'sevenz' ? '.7z' : `.${fmt}`;
    for (const ext of ['.zip', '.7z', '.rar']) {
      if (current.toLowerCase().endsWith(ext)) {
        return current.slice(0, -ext.length) + newExt;
      }
    }
    return current + newExt;
  }

  function changePackFormat(fmt: PackFormat) {
    packFormat = fmt;
    // FER-579: Ultra (text) is a 7z method. Leaving 7z drops it; entering 7z with a mostly-text
    // selection preselects it unless the user already chose a level (a hint, never forced).
    if (fmt !== 'sevenz' && packLevel === 'ultra-text') packLevel = 'normal';
    if (fmt === 'sevenz' && !packLevelTouched && d?.kind === 'pack' && isMostlyText(d.paths)) {
      packLevel = 'ultra-text';
    }
    if (d && d.kind === 'pack') {
      d.format = fmt;
      packTarget = withArchiveExt(packTarget || d.target, fmt);
      d.target = packTarget;
    }
  }
  /** FER-510: probe failed or threw — RAR stays hidden; a dialog opened as 'rar' falls back
   *  to ZIP (target extension included) with a message. LOCAL state only: mutating the
   *  store's dialog here would re-run the open effect (which reads d.format) and wipe the
   *  message again. */
  function rarUnavailable(reason?: string) {
    rarAvailable = false;
    if (packFormat === 'rar') {
      packFormat = 'zip';
      packTarget = withArchiveExt(packTarget, 'zip');
      error = reason
        ? t('dialog.pack.rarUnavailableReason', { reason })
        : t('dialog.pack.rarUnavailable');
    }
  }

  /** FER-510: 'rar' was requested but the probe has not OK'd it yet — nothing to submit. */
  const rarProbePending = $derived(rarProbing && packFormat === 'rar');

  /** FER-460 scan offer: "jangan tanya lagi" (offer preference only). */
  let fastDontAsk = $state(false);
  /** FER-460: initial focus of the scan offer = the safe "Scan biasa". */
  let safeScanBtn = $state<HTMLButtonElement | undefined>();
  let busy = $state(false);
  let error = $state('');
  let inputEl = $state<HTMLInputElement | undefined>();
  let commentDraft = $state('');
  let modalEl = $state<HTMLDivElement | undefined>();
  let deleteConfirmationBypassed = $state(false);

  // Reset per-dialog transient state whenever a dialog opens. FER-364: the
  // delete checkbox initializes FROM the dialog's carried `permanent` flag
  // (beginDelete) instead of a hardcoded false, so Shift+F8 opens with the
  // permanent confirm pre-checked (D05) — it stays user-editable while the
  // dialog is open and re-initializes on every new open.
  $effect(() => {
    const d = dialogs.current;
    // FER-577: only a NEW dialog re-runs this. Writing d.format / d.target from the format
    // radios must not re-open (re-probe WinRAR, unmount the focused radio).
    if (d) {
      untrack(() => {
        error = '';
        busy = false;
        delJob = null;
        delProgress = null;
        delShowProgress = false;
        permanent = d.kind === 'delete' ? d.permanent : false;
        const preferred = prefs.fileOperations.conflictPolicy;
        policy =
          d.kind === 'copy' || d.kind === 'move'
            ? preferred === 'keepBoth'
              ? 'rename'
              : preferred
            : 'ask';
        // FER-605: nothing on a device is ever overwritten.
        if (d.kind === 'copy' && d.portable === 'toDevice' && policy.startsWith('overwrite')) {
          policy = 'ask';
        }
        extractPolicy = 'skip';
        packLevel = 'normal';
        packLevelTouched = false;
        password = '';
        fastDontAsk = false;
        rarProbing = false;
        rarAvailable = false;
        name = d.kind === 'rename' ? d.original : d.kind === 'restoreTarget' ? d.initial : '';
        commentDraft = d.kind === 'comment' ? d.initial : '';
        if (d.kind === 'pack') {
          packFormat = d.format;
          packTarget = d.target;
          if (d.format === 'sevenz' && isMostlyText(d.paths)) packLevel = 'ultra-text';
          // FER-510: the RAR option only ever appears after the probe succeeded. A dialog
          // opened directly with format 'rar' (e.g. reopened after a failed RAR pack) shows a
          // checking note instead, cannot be submitted while checking, and falls back to ZIP
          // with a message when the probe fails.
          rarProbing = true;
          archiveRarToolProbe()
            .then((res) => {
              if (dialogs.current !== d) return;
              rarProbing = false;
              if (res && res.ok) {
                rarAvailable = true;
              } else {
                rarUnavailable(res?.reason);
              }
            })
            .catch((e) => {
              if (dialogs.current !== d) return;
              rarProbing = false;
              rarUnavailable(e instanceof FsError ? errorText(e) : undefined);
            });
          if (d.initialError) {
            error = d.initialError;
          }
        }
        if (d.kind === 'delete') {
          deleteConfirmationBypassed = !requiresDeleteConfirmation(
            d.permanent,
            prefs.fileOperations.confirmBeforeDeleting,
          );
          if (deleteConfirmationBypassed) queueMicrotask(() => void submitDelete(d.paths));
        } else {
          deleteConfirmationBypassed = false;
        }
        queueMicrotask(() => {
          if (inputEl) {
            inputEl.focus();
            inputEl.select();
            return;
          }
          if (dialogs.current?.kind === 'fastScanOffer' && safeScanBtn) {
            safeScanBtn.focus();
            return;
          }
          // FER-577: dialogs whose only dangerous button must never be reachable by a stray
          // Enter (quit) start on the safe one.
          const safe = modalEl?.querySelector<HTMLElement>('[data-autofocus]');
          if (safe) {
            safe.focus();
            return;
          }
          // Dialogs without an input (pack, test reports) opened by KEYBOARD
          // still need Enter/Escape to work: focus the modal itself. Never
          // steal focus when something inside the modal is already focused —
          // the MenuBar moves focus into menu-opened dialogs itself.
          const modal = modalEl;
          if (modal && !modal.contains(document.activeElement)) modal.focus();
        });
      });
    }
  });

  const d = $derived(dialogs.current);
  /** FER-579: the selection is mostly text, so 7z "Ultra (text)" (PPMd) is worth suggesting. */
  const packTextSuggested = $derived(
    d?.kind === 'pack' && packFormat === 'sevenz' && isMostlyText(d.paths),
  );

  // F2-14: live match count for the Select/Unselect Group preview.
  const groupMatchCount = $derived.by(() => {
    if (d?.kind !== 'selectGroup') return 0;
    const pane = activePane();
    if (!pane?.visibleEntries) return 0;
    const ci = !/linux/i.test(globalThis.navigator?.platform ?? '');
    return pane.visibleEntries().filter((e) => matchMasks(e.name, name, ci)).length;
  });

  function testOutcomeLabel(st: ArchiveTestOutcome): string {
    return t(`test.${st}`);
  }

  function formatMiB(bytes: number): string {
    return bytes >= 1024 * 1024
      ? `${(bytes / (1024 * 1024)).toFixed(1)} MiB`
      : `${Math.round(bytes / 1024)} KiB`;
  }

  /** 0..100 for the progress bar; null (indeterminate) when no total is known. */
  function progressPercent(p: {
    processedBytes: number;
    totalBytes?: number;
    processedEntries: number;
    totalEntries?: number;
  }): number | null {
    if (p.totalBytes && p.totalBytes > 0) {
      return Math.min(100, Math.round((p.processedBytes / p.totalBytes) * 100));
    }
    if (p.totalEntries && p.totalEntries > 0) {
      return Math.min(100, Math.round((p.processedEntries / p.totalEntries) * 100));
    }
    return null;
  }

  /** Submit the typed password once and clear the field (FER-73). */
  function submitPassword(retry: (password: string) => Promise<void>) {
    const typed = password;
    password = '';
    void retry(typed);
  }

  function fileNameOf(path: string): string {
    const cut = Math.max(path.lastIndexOf(String.fromCharCode(92)), path.lastIndexOf('/'));
    return path.slice(cut + 1);
  }

  function fail(e: unknown) {
    error = errorText(e);
    busy = false;
  }

  function submitSelectGroup(unselect: boolean) {
    const pane = activePane();
    if (!pane?.visibleEntries) return;
    const ci = !/linux/i.test(globalThis.navigator?.platform ?? '');
    const next = selectMatching(
      pane.visibleEntries(),
      name,
      { select: !unselect, caseInsensitive: ci },
      new Set(pane.markedPaths?.() ?? pane.selectedPaths()),
    );
    pane.selectPaths?.(next);
    dialogs.close();
  }

  async function submitSaveSelection(parent: string, names: string[]) {
    busy = true;
    try {
      // FER-512: only a NAME inside `parent` is sent; the backend refuses
      // anything with separators or traversal.
      const file = name.trim() || 'selection.json';
      await saveSelectionFile(parent, file, names);
      dialogs.close();
    } catch (e) {
      fail(e);
    }
  }

  async function submitLoadSelection(d: { kind: 'loadSelection'; parent: string }) {
    const pane = activePane();
    if (!pane?.visibleEntries) return;
    busy = true;
    try {
      // FER-512: only a NAME inside `parent` is sent; same default as Save.
      const file = name.trim() || 'selection.json';
      const doc = await loadSelectionFile(d.parent, file);
      const saved = parseSelectionFile(JSON.stringify(doc));
      const applied = applySavedSelection(pane.visibleEntries(), saved);
      pane.selectPaths?.(applied.selected);
      dialogs.close();
      if (applied.missing.length > 0) {
        dialogs.open({
          kind: 'error',
          title: t('title.loadSelection'),
          message: t('mark.restored', {
            restored: applied.selected.length,
            total: saved.names.length,
            missing: applied.missing.length,
          }),
        });
      }
    } catch (e) {
      fail(e);
    }
  }

  /** F2-15: apply the custom mask as the active pane's Show filter preset. */
  function submitShowFilter() {
    const pattern = name.trim();
    viewState.setFilterMode(ui.activePane, pattern ? 'custom' : 'all', pattern);
    dialogs.close();
  }

  /** F2-27: write the edited comment (empty clears it) and refresh the map. */
  async function submitComment(path: string) {
    busy = true;
    try {
      await comments.set(ui.activePane, path, commentDraft);
      dialogs.close();
    } catch (e) {
      fail(e);
    }
  }

  // FER-601: close first, so a dialog the action opens is not closed with this one.
  function submitDanger(run: () => void) {
    dialogs.close();
    run();
  }

  function submitRestoreTarget(run: (dir: string) => void) {
    const dir = name.trim();
    dialogs.close();
    run(dir);
  }

  /** F2-27: confirmed quit — closes the (last) window, ending the app. */
  function confirmQuit() {
    void cancelAllAndQuit();
    dialogs.close();
  }

  /** F7: create a folder and put the cursor on it, so Enter opens it straight away. */
  async function submitMkdir(parent: string) {
    busy = true;
    try {
      const entry = await createEntry('dir', parent, name);
      dialogs.close();
      const pane = activePane();
      pane?.refresh();
      // Same as Shift+F4: path-based cursor set after refresh(); the re-list keeps it.
      pane?.selectPaths?.([], entry.path);
    } catch (e) {
      fail(e);
    }
  }

  /** Shift+F4: create an empty file, put the cursor on it, then open it with its default app. */
  async function submitNewFile(parent: string) {
    busy = true;
    try {
      const entry = await createEntry('file', parent, name);
      dialogs.close();
      const pane = activePane();
      pane?.refresh();
      // Path-based cursor: set after refresh() (which clears the selection); the re-list keeps it.
      pane?.selectPaths?.([], entry.path);
      // The file exists even when no app opens it: an open failure must not reopen the dialog.
      void shellOpen(entry.path, activity.recordingActive).catch(() => undefined);
    } catch (e) {
      fail(e);
    }
  }

  async function submitRename(path: string) {
    busy = true;
    try {
      const updated = await renameEntry(path, name);
      noteScopeMutation([path, updated.path]); // DSK-06.3: old and new location
      activity.noteFsChange(); // sidebar Recent/Frequent labels follow the rename
      dialogs.close();
      activePane()?.refresh();
    } catch (e) {
      fail(e);
    }
  }

  /** FER-605: the device direction of a copy dialog. */
  function portableOf(d: object): 'toDisk' | 'toDevice' | undefined {
    return 'portable' in d ? (d.portable as 'toDisk' | 'toDevice' | undefined) : undefined;
  }

  function wholeFolderOf(d: object): boolean {
    return 'wholeFolder' in d && d.wholeFolder === true;
  }

  async function submitCopy(
    kind: 'copy' | 'move',
    paths: string[],
    target: string,
    clipboardSequence?: number,
    portable?: 'toDisk' | 'toDevice',
    wholeFolder = false,
  ) {
    busy = true;
    try {
      if (portable === 'toDisk') await portableCopyFrom(paths, target, policy, wholeFolder);
      else if (portable === 'toDevice') {
        const opId = await portableCopyTo(paths, target, policy);
        // A device folder has no watcher: list it again when the copy ends.
        ops.watchTerminal(opId, () => refreshPanesMatching(target));
      } else if (kind === 'copy') await enqueueCopy(paths, target, policy);
      else {
        const opId = await enqueueMove(paths, target, policy);
        // DSK-06.3: the queued move is observed to its terminal state — the
        // scan goes stale only once the operation actually did work.
        recordQueuedMove(opId, paths, target);
        // FER-572: a pasted CUT empties the clipboard once the move really completed (as
        // Explorer does), so the same files cannot be pasted a second time.
        if (clipboardSequence !== undefined) {
          ops.watchTerminal(opId, (p) => {
            if (p.state === 'completed') void clipboardFinishCut(clipboardSequence).catch(() => {});
          });
        }
      }
      dialogs.close();
      revealQueueForTransfer();
    } catch (e) {
      fail(e);
    }
  }

  function submitPack(paths: string[], target: string, fmt: PackFormat) {
    busy = true;
    const level = packLevel;
    // FER-578: Esc / Background docks the job; its outcome is then kept in the dock instead of
    // opening a dialog over whatever the user is doing now.
    const flow = jobs.begin({ kind: 'pack', title: t('title.pack'), subject: target });
    dialogs
      .withProgress(
        { title: t('title.pack'), archivePath: target },
        (requestId) => runPack({ paths, target, format: fmt, requestId, level }),
        flow,
      )
      .then(() => {
        // withProgress already removed the progress dialog. Never `dialogs.close()` here: by now
        // the current dialog belongs to someone else (e.g. another job's password prompt).
        // `busy` is shared by every dialog; a docked pack must not reset another one's.
        if (!flow.docked) busy = false;
        jobs.finish(flow, 'done', {
          summary: t('dialog.pack.done', { name: baseName(target) }),
        });
        activePane()?.refresh();
      })
      .catch((e) => {
        if (!flow.docked) busy = false;
        if (isCancelledError(e)) {
          jobs.finish(flow, 'canceled', { summary: t('dialog.pack.cancelled') });
          return;
        }
        const msg = errorText(e);
        const reopen = () =>
          dialogs.open({ kind: 'pack', paths, target, format: fmt, initialError: msg });
        if (flow.docked) {
          jobs.finish(flow, 'failed', {
            summary: t('dialog.pack.failed', { name: baseName(target) }),
            result: { label: t('dialog.seeError'), open: reopen },
          });
        } else {
          jobs.finish(flow, 'failed', { silent: true });
          reopen();
        }
      });
  }

  function deleteSubject(paths: string[]): string {
    return paths.length === 1 ? baseName(paths[0]!) : t('common.items', { count: paths.length });
  }

  /**
   * FER-585: the confirmed delete runs as a backend job (progress, cancel) registered in jobsStore.
   * The confirmation and the permanent / Recycle Bin choice are already made. Esc / Background
   * docks the job; its outcome is then kept in the dock instead of opening a dialog.
   */
  async function submitDelete(paths: string[]) {
    busy = true;
    const dlg = d;
    if (dlg?.kind === 'delete') dialogs.beginDeleteRun(dlg);
    const perm = permanent;
    const inRecent = activePane()?.readOnlyView === true;
    const requestId = newDeleteRequestId();
    const flow = jobs.begin({
      kind: 'delete',
      title: t(perm ? 'title.deletePermanently' : 'title.delete'),
      subject: deleteSubject(paths),
    });
    jobs.attempt(flow, requestId);
    jobs.setCancelHook(flow, () => void deleteCancel(requestId));
    jobs.update(flow, { totalEntries: paths.length });
    delJob = flow;
    delProgress = { done: 0, total: paths.length, entries: 0 };
    delShowProgress = false;
    const timer = setTimeout(() => {
      if (delJob === flow && !flow.docked) delShowProgress = true;
    }, DELETE_PROGRESS_DELAY_MS);
    // The clicked button is disabled now and drops the focus; keep it inside the dialog so Esc
    // (Background) works from the first moment.
    void tick().then(() => {
      if (delJob === flow && !flow.docked) modalEl?.focus();
    });
    try {
      const result = await runDelete(paths, perm, requestId, (p) => {
        jobs.update(flow, {
          processedEntries: p.done,
          totalEntries: p.total,
          currentMember: p.currentName,
        });
        flow.summary = t('dialog.delete.progressItems', { done: p.done, total: p.total });
        if (delJob === flow) delProgress = p;
      });
      if (deleteChangedDisk(result)) {
        // DSK-06.3: something was deleted - a touching scan is stale.
        noteScopeMutation(paths);
        activity.noteFsChange();
      }
      // FER-600: deleted from the Recent view - drop exactly the items that are gone.
      if (inRecent) recentStore.forget(deleteDone(paths, result));
      activePane()?.refresh();
      const problems = deleteProblemText(result);
      if (flow.docked) {
        jobs.finish(flow, deleteOutcome(result), {
          summary: deleteSummary(result),
          result: deleteHasProblems(result)
            ? {
                label: t('dialog.seeResult'),
                open: () =>
                  dialogs.open({ kind: 'error', title: t('title.delete'), message: problems }),
              }
            : undefined,
        });
        return;
      }
      jobs.finish(flow, deleteOutcome(result), { silent: true });
      if (problems) {
        error = problems;
        busy = false;
        // A cancel left items behind: another Delete continues with exactly those.
        if (result.cancelled && dlg?.kind === 'delete') dlg.paths = deleteRemaining(result);
        return;
      }
      dialogs.close();
    } catch (e) {
      const cancelled = isCancelledError(e);
      if (flow.docked) {
        const msg = errorText(e);
        jobs.finish(flow, cancelled ? 'canceled' : 'failed', {
          summary: t(cancelled ? 'delete.summary.cancelledShort' : 'delete.summary.failedShort'),
          result: cancelled
            ? undefined
            : {
                label: t('dialog.seeError'),
                open: () => dialogs.open({ kind: 'error', title: t('title.delete'), message: msg }),
              },
        });
      } else {
        jobs.finish(flow, cancelled ? 'canceled' : 'failed', { silent: true });
        fail(e);
      }
    } finally {
      clearTimeout(timer);
      if (delJob === flow) delShowProgress = false;
      if (!flow.docked) dialogs.endDeleteRun();
    }
  }

  /** Esc / Background on a running delete: it carries on in the dock (Alt+B). */
  function deleteToBackground() {
    const flow = delJob;
    if (!flow || flow.docked) return;
    jobs.dock(flow);
    dialogs.endDeleteRun();
    busy = false;
    dialogs.close();
    toast.show(t('toast.deleteBackground'));
  }

  function cancelDelete() {
    if (!delJob || delJob.docked) return;
    jobs.cancel(delJob);
    // The Cancel button is disabled now and drops the focus; keep it in the dialog so Esc
    // (Background) still works while the job winds down.
    const flow = delJob;
    void tick().then(() => {
      if (delJob === flow && !flow.docked) modalEl?.focus();
    });
  }

  /** Esc cancels. A sync-driven delete holds the folder lease through its dialog: closing the
   *  dialog settles it and releases the lease while the delete is still running (FER-549
   *  R2-P3-3), so Esc is ignored while it runs. Other dialogs close on Escape as before. */
  function onEscape() {
    if (busy && d?.kind === 'delete') {
      if (d.onSettled) return;
      // FER-585: a running delete goes to the background (FER-578 convention); it does not stop.
      if (delJob && !delJob.docked) {
        deleteToBackground();
        return;
      }
    }
    dialogs.close();
  }

  /**
   * FER-577 (X2): `use:dialog` calls this only for an Enter that is NOT on a button, link,
   * select or textarea (those activate themselves), i.e. on the dialog itself or on a text
   * field / radio / checkbox.
   */
  function onEnter(e: KeyboardEvent, t: HTMLElement) {
    if (busy) return;
    // A held-down or doubled Enter must never confirm a destructive / overwriting dialog.
    if (
      e.repeat &&
      (d?.kind === 'delete' ||
        d?.kind === 'confirmDanger' ||
        d?.kind === 'copy' ||
        d?.kind === 'move')
    )
      return;
    // Delete is destructive: only a bare Enter on the dialog itself confirms. Enter on the
    // "permanently" checkbox does nothing (Space toggles it).
    if ((d?.kind === 'delete' || d?.kind === 'confirmDanger') && t !== modalEl) return;
    if (d?.kind === 'mkdir' && name.trim()) void submitMkdir(d.parent);
    else if (d?.kind === 'newfile' && name.trim()) void submitNewFile(d.parent);
    else if (d?.kind === 'rename' && name.trim()) void submitRename(d.path);
    else if (d?.kind === 'delete') void submitDelete(d.paths);
    else if (d?.kind === 'confirmDanger') submitDanger(d.run);
    else if (d?.kind === 'restoreTarget' && name.trim()) submitRestoreTarget(d.run);
    else if (d?.kind === 'selectGroup' && name.trim()) submitSelectGroup(d.unselect);
    else if (d?.kind === 'saveSelection') void submitSaveSelection(d.parent, d.names);
    else if (d?.kind === 'loadSelection') void submitLoadSelection(d);
    else if (d?.kind === 'showFilter') submitShowFilter();
    else if (d?.kind === 'comment') void submitComment(d.path);
    else if (d?.kind === 'pack' && !rarProbePending)
      submitPack(d.paths, packTarget || d.target, packFormat);
    else if (d?.kind === 'extractConflicts') dialogs.confirmExtractConflicts(extractPolicy);
    else if (d?.kind === 'password' && password.trim()) submitPassword(d.retry);
    else if (d?.kind === 'fastScanOffer') d.choose('normal', fastDontAsk);
    else if (d?.kind === 'error' || d?.kind === 'testReport' || d?.kind === 'extractSummary')
      dialogs.close();
    else if (
      (d?.kind === 'copy' || d?.kind === 'move') &&
      !(d.conflicts.length > 0 && policy === 'ask')
    ) {
      // FER-577 (N6): with conflicts and an overwriting policy (preference), a bare Enter on
      // the dialog itself must not replace files at once. It only moves focus onto the chosen
      // policy radio, so the user sees what will be overwritten; a second Enter (from the
      // radio) or the Copy/Move button confirms.
      if (
        d.conflicts.length > 0 &&
        (policy === 'overwrite' || policy === 'overwriteOlder') &&
        t === modalEl
      ) {
        modalEl?.querySelector<HTMLElement>('input[name="policy"]:checked')?.focus();
        return;
      }
      void submitCopy(
        d.kind,
        d.paths,
        d.target,
        d.clipboardSequence,
        portableOf(d),
        wholeFolderOf(d),
      );
    } else if (d?.kind === 'multipart') {
      if (d.info.kind === 'notFirst' && d.info.firstExists) dialogs.openFirstPart();
      else dialogs.close();
    }
    // quitConfirm / archiveProgress: a bare Enter does nothing (no accidental quit / cancel).
  }

  const dialogOpts = { onEscape, onEnter };
</script>

{#if d}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="scrim"
    onmousedown={() =>
      !busy && d.kind !== 'archiveProgress' && d.kind !== 'deviceBusy' && dialogs.close()}
  ></div>
  <div
    class="modal"
    role="dialog"
    aria-modal="true"
    aria-labelledby="dlg-title"
    data-kind={d.kind}
    tabindex="-1"
    bind:this={modalEl}
    use:dialog={dialogOpts}
  >
    {#if d.kind === 'mkdir'}
      <h2 id="dlg-title">{t('dialog.mkdir.title')}</h2>
      <p class="path mono">{d.parent}</p>
      <input
        bind:this={inputEl}
        bind:value={name}
        placeholder={t('dialog.mkdir.placeholder')}
        spellcheck="false"
        disabled={busy}
      />
    {:else if d.kind === 'newfile'}
      <h2 id="dlg-title">{t('dialog.newfile.title')}</h2>
      <p class="path mono">{d.parent}</p>
      <label>
        <Mnemonic label={t('dialog.newfile.label')} />
        <input
          bind:this={inputEl}
          bind:value={name}
          placeholder={t('dialog.newfile.placeholder')}
          spellcheck="false"
          disabled={busy}
        />
      </label>
    {:else if d.kind === 'rename'}
      <h2 id="dlg-title">{t('dialog.rename.title')}</h2>
      <p class="path mono">{d.original}</p>
      <input
        bind:this={inputEl}
        bind:value={name}
        placeholder={t('dialog.rename.placeholder')}
        spellcheck="false"
        disabled={busy}
      />
    {:else if d.kind === 'copy' || d.kind === 'move'}
      <h2 id="dlg-title">
        {t(d.kind === 'copy' ? 'dialog.copy.title' : 'dialog.move.title', {
          count: d.paths.length,
        })}
      </h2>
      <p>
        <span class="mono">{d.totalFiles}</span>
        {t('dialog.copy.files')} ·
        <span class="mono">{(d.totalBytes / 1024 / 1024).toFixed(1)}</span> MB →
        <span class="mono">{d.target}</span>
      </p>
      {#if d.conflicts.length > 0}
        <p class="error">
          {t('dialog.copy.conflicts', { count: d.conflicts.length })}
        </p>
        <ul class="list">
          {#each d.conflicts.slice(0, 4) as c (c.dest)}
            <li class="mono">{c.dest}</li>
          {/each}
        </ul>
        <div class="policies" role="radiogroup" aria-label={t('dialog.conflictPolicy')} use:roving>
          {#each ([['skip', 'dialog.policy.skip'], ['overwrite', 'dialog.policy.overwrite'], ['overwriteOlder', 'dialog.policy.overwriteOlder'], ['rename', 'dialog.policy.keepBoth']] as const).filter(([v]) => portableOf(d) !== 'toDevice' || !v.startsWith('overwrite')) as [val, label] (val)}
            <label class="check">
              <input type="radio" name="policy" bind:group={policy} value={val} disabled={busy} />
              <Mnemonic label={t(label)} />
            </label>
          {/each}
        </div>
      {/if}
    {:else if d.kind === 'delete'}
      <h2 id="dlg-title">
        {t(permanent ? 'dialog.delete.titlePermanent' : 'dialog.delete.title')}
      </h2>
      <p>
        {t('dialog.delete.question', { count: d.paths.length })}
        {#if !permanent}<span class="dim">{t('dialog.delete.toRecycleBin')}</span>{/if}
      </p>
      <ul class="list">
        {#each d.paths.slice(0, 5) as p (p)}
          <li class="mono">{p}</li>
        {/each}
        {#if d.paths.length > 5}<li class="dim">
            {t('common.andMore', { count: d.paths.length - 5 })}
          </li>{/if}
      </ul>
      <label class="check">
        <input
          type="checkbox"
          bind:checked={permanent}
          disabled={busy || deleteConfirmationBypassed}
        />
        <Mnemonic label={t('dialog.delete.permanently')} />
      </label>
      {#if busy && delJob && delShowProgress && delProgress}
        <!-- FER-585: shown only when the delete takes longer than a moment. -->
        {@const pct =
          delProgress.total > 0 ? Math.round((delProgress.done / delProgress.total) * 100) : null}
        <div
          class="job-bar"
          role="progressbar"
          aria-label={t('dialog.delete.progress')}
          aria-valuemin="0"
          aria-valuemax="100"
          aria-valuenow={pct ?? undefined}
          data-testid="delete-progress"
        >
          <div class="job-fill" style:width={pct === null ? undefined : `${pct}%`}></div>
        </div>
        <p class="job-meta" role="status">
          {t('dialog.delete.progressItems', { done: delProgress.done, total: delProgress.total })}
        </p>
        {#if delProgress.entries > 0}<p class="job-meta" data-testid="delete-progress-detail">
            {deleteProgressDetail(delProgress)}
          </p>{/if}
        {#if delProgress.currentName}<p class="path mono">{delProgress.currentName}</p>{/if}
        {#if delJob.state === 'cancelling'}<p class="job-meta" role="status">
            {t('dialog.cancelling')}
          </p>{/if}
      {/if}
    {:else if d.kind === 'password'}
      <h2 id="dlg-title">{t('dialog.password.title')}</h2>
      <p class="path mono">{d.archivePath}</p>
      {#if d.message}<p class="error" role="alert">{d.message}</p>{/if}
      <input
        bind:this={inputEl}
        bind:value={password}
        type="password"
        autocomplete="off"
        placeholder={t('dialog.password.placeholder')}
        disabled={busy}
      />
    {:else if d.kind === 'confirmDanger'}
      <h2 id="dlg-title">{d.title}</h2>
      <p>{d.message}</p>
      {#if d.items.length > 0}
        <ul class="list">
          {#each d.items.slice(0, 5) as p, i (i)}
            <li class="mono">{p}</li>
          {/each}
          {#if d.items.length > 5}<li class="dim">
              {t('common.andMore', { count: d.items.length - 5 })}
            </li>{/if}
        </ul>
      {/if}
    {:else if d.kind === 'restoreTarget'}
      <h2 id="dlg-title">{t('dialog.restoreTarget.title')}</h2>
      <p>{t('dialog.restoreTarget.question', { count: d.count })}</p>
      <input
        bind:this={inputEl}
        bind:value={name}
        aria-label={t('dialog.restoreTarget.label')}
        placeholder={t('dialog.restoreTarget.placeholder')}
        spellcheck="false"
      />
    {:else if d.kind === 'extractConflicts'}
      <!-- FER-368 (D21): ONE ask for the whole extraction batch. -->
      <h2 id="dlg-title">{d.title ?? t('dialog.extractConflicts.title')}</h2>
      <p>
        {t('dialog.extractConflicts.count', { count: d.conflicts.length })}
        <span class="mono">{d.target}</span>.
      </p>
      <ul class="list">
        {#each d.conflicts.slice(0, 20) as c (c.destinationPath)}
          <li class="mono">{c.destinationPath}</li>
        {/each}
        {#if d.conflicts.length > 20}
          <li class="dim">{t('common.andMore', { count: d.conflicts.length - 20 })}</li>
        {/if}
      </ul>
      <div class="policies" role="radiogroup" aria-label={t('dialog.conflictPolicy')} use:roving>
        {#each [['skip', 'dialog.policy.skip'], ['overwrite', 'dialog.policy.overwrite'], ['rename', 'dialog.policy.renameAuto']] as const as [val, label] (val)}
          <label class="check">
            <input
              type="radio"
              name="extractPolicy"
              bind:group={extractPolicy}
              value={val}
              disabled={busy}
            />
            <Mnemonic label={t(label)} />
          </label>
        {/each}
      </div>
    {:else if d.kind === 'pack'}
      <h2 id="dlg-title">{t('dialog.pack.title')}</h2>
      <p>
        {t('dialog.pack.count', { count: d.paths.length })} →
        <span class="mono">{packTarget || d.target}</span>
      </p>
      <p class="dim" id="pack-format-label">{t('dialog.pack.format')}</p>
      <div class="policies" role="radiogroup" aria-labelledby="pack-format-label" use:roving>
        {#each packFormats as fmtVal (fmtVal)}
          <label class="check">
            <input
              type="radio"
              name="packFormat"
              bind:group={packFormat}
              value={fmtVal}
              onchange={() => changePackFormat(fmtVal)}
              disabled={busy}
            />
            <Mnemonic label={PACK_FORMAT_MNEMONIC[fmtVal]} />
          </label>
        {/each}
      </div>
      {#if rarProbing}
        <p class="dim" data-testid="rar-probing">{t('dialog.pack.checkingRar')}</p>
      {/if}
      <p class="dim" id="pack-level-label">{t('dialog.pack.compression')}</p>
      <div class="policies" role="radiogroup" aria-labelledby="pack-level-label" use:roving>
        {#each packLevelChoices as [val, label] (val)}
          <label class="check">
            <input
              type="radio"
              name="packLevel"
              bind:group={packLevel}
              value={val}
              onchange={() => {
                packLevel = val as ArchiveCompressionLevel;
                packLevelTouched = true;
              }}
              disabled={busy}
            />
            <Mnemonic label={t(label)} />
          </label>
        {/each}
      </div>
      {#if packFormat === 'sevenz'}
        <p class="dim" data-testid="pack-ultra-text-hint">
          {t(packTextSuggested ? 'dialog.pack.ultraSuggested' : 'dialog.pack.ultraHint')}
        </p>
      {/if}
    {:else if d.kind === 'selectGroup'}
      <h2 id="dlg-title">
        {t(d.unselect ? 'dialog.unselectGroup.title' : 'dialog.selectGroup.title')}
      </h2>
      <p class="path mono">{d.parent}</p>
      <input
        bind:this={inputEl}
        bind:value={name}
        placeholder="*.txt; report-??.csv"
        spellcheck="false"
        disabled={busy}
      />
      <p class="dim">
        {t('dialog.selectGroup.matches', { count: groupMatchCount })}
      </p>
    {:else if d.kind === 'saveSelection'}
      <h2 id="dlg-title">{t('dialog.saveSelection.title')}</h2>
      <p class="path mono">{d.parent}</p>
      <p>
        {t('dialog.saveSelection.body', { count: d.names.length })}
      </p>
      <input
        bind:this={inputEl}
        bind:value={name}
        placeholder="selection.json"
        spellcheck="false"
        disabled={busy}
      />
    {:else if d.kind === 'loadSelection'}
      <h2 id="dlg-title">{t('dialog.loadSelection.title')}</h2>
      <p class="path mono">{d.parent}</p>
      <p>{t('dialog.loadSelection.body')}</p>
      <input
        bind:this={inputEl}
        bind:value={name}
        placeholder="selection.json"
        spellcheck="false"
        disabled={busy}
      />
    {:else if d.kind === 'showFilter'}
      <h2 id="dlg-title">{t('dialog.filter.title')}</h2>
      <p class="path mono">{d.parent}</p>
      <input
        bind:this={inputEl}
        bind:value={name}
        placeholder={t('dialog.filter.placeholder')}
        spellcheck="false"
        disabled={busy}
      />
    {:else if d.kind === 'comment'}
      <h2 id="dlg-title">{t('dialog.comment.title')}</h2>
      <p class="path mono">{d.name}</p>
      <input
        bind:this={inputEl}
        bind:value={commentDraft}
        placeholder={t('dialog.comment.placeholder')}
        spellcheck="false"
        disabled={busy}
      />
    {:else if d.kind === 'quitConfirm'}
      <h2 id="dlg-title">{t('dialog.quit.title')}</h2>
      <p>
        {t('dialog.quit.body', { count: d.operations })}
      </p>
    {:else if d.kind === 'fastScanOffer'}
      <h2 id="dlg-title">{t('dialog.scan.title')}</h2>
      {#if d.purpose === 'sync'}
        <p>{t('dialog.scan.syncBody', { volume: d.volume })}</p>
        <p class="path mono">{d.root}</p>
        <p class="path mono">{d.rightRoot}</p>
      {:else}
        {#if d.indexAvailable}
          <p>
            <strong>{t('dialog.scan.indexHead')}</strong>
            {t('dialog.scan.indexBody')}
          </p>
        {/if}
        {#if d.fastAvailable !== false}
          <p>{t('dialog.scan.fastBody', { volume: d.volume })}</p>
        {/if}
        <p class="path mono">{d.root}</p>
      {/if}
      <label class="check">
        <input type="checkbox" bind:checked={fastDontAsk} />
        <Mnemonic label={t('dialog.scan.dontAsk')} />
      </label>
    {:else if d.kind === 'archiveProgress'}
      <!-- FER-79: running extract / Test Archive job. Batal and Esc cancel it. -->
      <h2 id="dlg-title">{d.title}{d.position ? ` (${d.position})` : ''}</h2>
      <p class="path mono">{d.archivePath}</p>
      {@const pct = progressPercent(d)}
      <div
        class="job-bar"
        role="progressbar"
        aria-label={t('dialog.progress.label')}
        aria-valuemin="0"
        aria-valuemax="100"
        aria-valuenow={pct ?? undefined}
      >
        <div
          class="job-fill"
          class:indeterminate={pct === null}
          style:width={pct === null ? undefined : `${pct}%`}
        ></div>
      </div>
      <p class="job-meta">
        {formatMiB(d.processedBytes)}{d.totalBytes ? ` / ${formatMiB(d.totalBytes)}` : ''}
        · {d.processedEntries}{d.totalEntries ? ` / ${d.totalEntries}` : ''}
        {t('dialog.progress.members')}
        {#if d.writtenEntries !== undefined}
          · {t('dialog.progress.written', { count: d.writtenEntries })}
        {/if}
        {#if d.skippedEntries !== undefined && d.skippedEntries > 0}
          · {t('dialog.progress.skipped', { count: d.skippedEntries })}
        {/if}
      </p>
      {#if d.currentMember}<p class="path mono">{d.currentMember}</p>{/if}
      {#if d.cancelling}<p class="job-meta" role="status">
          {t('dialog.progress.cancelling')}
        </p>{/if}
    {:else if d.kind === 'multipart'}
      <!-- FER-75: a volume that cannot be used alone. -->
      <h2 id="dlg-title">{t('dialog.multipart.title')}</h2>
      <p class="path mono">{d.archivePath}</p>
      {#if d.info.kind === 'notFirst'}
        <p>{t('dialog.multipart.part', { part: d.info.part })}</p>
        {#if d.info.firstExists}
          <p>
            {t('dialog.multipart.openFirstNamed')} <span class="mono">{d.info.firstName}</span>
          </p>
        {:else}
          <p>
            {t('dialog.multipart.firstMissingBefore')}<span class="mono">{d.info.firstName}</span
            >{t('dialog.multipart.firstMissingAfter')}
          </p>
        {/if}
      {:else if d.info.kind === 'missing'}
        <p>{t('dialog.multipart.missing')}</p>
        <ul class="tr-fail">
          {#each d.info.missing as m (m)}<li class="mono">{m}</li>{/each}
        </ul>
      {/if}
    {:else if d.kind === 'deviceBusy'}
      <h2 id="dlg-title">{t(d.title)}</h2>
      <p role="status">{t('device.busyNote')}</p>
    {:else if d.kind === 'error'}
      <h2 id="dlg-title">{d.title}</h2>
      <p style="white-space: pre-wrap;">{d.message}</p>
    {:else if d.kind === 'testReport'}
      <h2 id="dlg-title">{d.title}</h2>
      <ul class="test-report" aria-label={t('dialog.test.results')}>
        {#each d.reports as r (r.archivePath)}
          <li class={`tr tr-${r.status}`}>
            <div class="tr-head">
              <span class="tr-badge">{testOutcomeLabel(r.status)}</span>
              <span class="tr-name mono">{fileNameOf(r.archivePath)}</span>
              <span class="tr-meta"
                >{t('dialog.test.members', { passed: r.passed, total: r.total })}{r.durationMs !==
                undefined
                  ? ` · ${t('dialog.test.seconds', { seconds: (r.durationMs / 1000).toFixed(2) })}`
                  : ''}</span
              >
            </div>
            {#if r.note}<p class="tr-note">{r.note}</p>{/if}
            {#if r.failures.length > 0}
              <ul class="tr-fail">
                {#each r.failures as f, i (`${i}:${f.memberPath}`)}
                  <li>
                    <span class="mono">{sanitizeMemberPath(f.memberPath)}</span> · {f.message}
                  </li>
                {/each}
              </ul>
            {/if}
          </li>
        {/each}
      </ul>
    {:else if d.kind === 'extractSummary'}
      <h2 id="dlg-title">{d.title ?? t('extract.done')}</h2>
      {#if d.target}<p class="path mono">{d.target}</p>{/if}
      <div class="extract-summary">
        <p>{t('dialog.summary.written', { count: d.written })}</p>
        <p>{t('dialog.summary.skipped', { count: d.skipped })}</p>
        {#if d.renamed !== undefined}
          <p>{t('dialog.summary.renamed', { count: d.renamed })}</p>
        {/if}
      </div>
    {/if}

    {#if error}<p class="error" role="alert">{error}</p>{/if}

    {#if d.kind === 'archiveProgress'}
      <div class="actions">
        <button class="ghost" onclick={() => dialogs.cancelArchiveJob()} disabled={d.cancelling}>
          {t('dialog.progress.cancel')}
        </button>
        <!-- FER-578: Esc does the same; the job keeps running in the dock (Alt+B). -->
        <button
          class="primary"
          data-autofocus
          data-testid="job-background"
          title={t('dialog.progress.backgroundTitle')}
          onclick={() => dialogs.sendToBackground()}
        >
          <Mnemonic label={t('dialog.background')} />
        </button>
      </div>
    {:else if d.kind === 'multipart'}
      <div class="actions">
        <button class="ghost" onclick={() => dialogs.close()}>{t('dialog.multipart.close')}</button>
        {#if d.info.kind === 'notFirst' && d.info.firstExists}
          <button class="primary" onclick={() => dialogs.openFirstPart()}>
            {t('dialog.multipart.openFirst')}
          </button>
        {/if}
      </div>
    {:else if d.kind === 'extractSummary'}
      <div class="actions">
        <button class="primary" onclick={() => dialogs.close()}
          >{t('dialog.multipart.close')}</button
        >
      </div>
    {:else if d.kind === 'deviceBusy'}
      <div class="actions">
        <!-- Not focused on open: a stray Enter or Space must not cancel. -->
        <button class="primary" onclick={() => dialogs.close()}>{t('common.cancel')}</button>
      </div>
    {:else if d.kind !== 'error' && d.kind !== 'testReport'}
      <div class="actions">
        <button
          class="ghost"
          data-autofocus={d.kind === 'quitConfirm' ? '' : undefined}
          onclick={() => (d.kind === 'delete' && busy && delJob ? cancelDelete() : dialogs.close())}
          disabled={(busy && !(d.kind === 'delete' && delJob && delShowProgress)) ||
            delJob?.state === 'cancelling'}>{t('common.cancel')}</button
        >
        {#if d.kind === 'mkdir'}
          <button
            class="primary"
            onclick={() => void submitMkdir(d.parent)}
            disabled={busy || !name.trim()}
          >
            <Mnemonic label={t('dialog.create')} />
          </button>
        {:else if d.kind === 'newfile'}
          <button
            class="primary"
            onclick={() => void submitNewFile(d.parent)}
            disabled={busy || !name.trim()}
          >
            <Mnemonic label={t('dialog.create')} />
          </button>
        {:else if d.kind === 'rename'}
          <button
            class="primary"
            onclick={() => void submitRename(d.path)}
            disabled={busy || !name.trim()}
          >
            <Mnemonic label={t('dialog.rename.confirm')} />
          </button>
        {:else if d.kind === 'password'}
          <button
            class="primary"
            onclick={() => submitPassword(d.retry)}
            disabled={busy || !password}
          >
            <Mnemonic label={t('dialog.password.confirm')} />
          </button>
        {:else if d.kind === 'pack'}
          <button
            class="primary"
            onclick={() => void submitPack(d.paths, packTarget || d.target, packFormat)}
            disabled={busy || rarProbePending}
          >
            <Mnemonic label={t('dialog.pack.confirm')} />
          </button>
        {:else if d.kind === 'extractConflicts'}
          <!-- FER-368: the single whole-batch decision (apply-all inherent). -->
          <button
            class="primary"
            onclick={() => dialogs.confirmExtractConflicts(extractPolicy)}
            disabled={busy}
          >
            <Mnemonic label={d.confirmLabel ?? t('dialog.extract.confirm')} />
          </button>
        {:else if d.kind === 'confirmDanger'}
          <button class="primary danger" onclick={() => submitDanger(d.run)}>
            {d.confirmLabel}
          </button>
        {:else if d.kind === 'restoreTarget'}
          <button
            class="primary"
            onclick={() => submitRestoreTarget(d.run)}
            disabled={!name.trim()}
          >
            <Mnemonic label={t('dialog.continue')} />
          </button>
        {:else if d.kind === 'copy' || d.kind === 'move'}
          <button
            class="primary"
            onclick={() =>
              void submitCopy(
                d.kind,
                d.paths,
                d.target,
                d.clipboardSequence,
                portableOf(d),
                wholeFolderOf(d),
              )}
            disabled={busy || (d.conflicts.length > 0 && policy === 'ask')}
          >
            <Mnemonic
              label={t(d.kind === 'copy' ? 'dialog.copy.confirm' : 'dialog.move.confirm')}
            />
          </button>
        {:else if d.kind === 'selectGroup'}
          <button
            class="primary"
            onclick={() => submitSelectGroup(d.unselect)}
            disabled={busy || !name.trim()}
          >
            <Mnemonic label={t(d.unselect ? 'dialog.unselect.confirm' : 'dialog.select.confirm')} />
          </button>
        {:else if d.kind === 'saveSelection'}
          <button
            class="primary"
            onclick={() => void submitSaveSelection(d.parent, d.names)}
            disabled={busy}
          >
            <Mnemonic label={t('dialog.save')} />
          </button>
        {:else if d.kind === 'loadSelection'}
          <button class="primary" onclick={() => void submitLoadSelection(d)} disabled={busy}>
            <Mnemonic label={t('dialog.load')} />
          </button>
        {:else if d.kind === 'showFilter'}
          <button class="primary" onclick={submitShowFilter} disabled={busy}
            ><Mnemonic label={t('dialog.filter.confirm')} /></button
          >
        {:else if d.kind === 'comment'}
          <button class="primary" onclick={() => void submitComment(d.path)} disabled={busy}>
            <Mnemonic label={t('dialog.save')} />
          </button>
        {:else if d.kind === 'quitConfirm'}
          <button class="primary danger" onclick={confirmQuit}>{t('dialog.quit.confirm')}</button>
        {:else if d.kind === 'fastScanOffer'}
          <button
            class="ghost"
            bind:this={safeScanBtn}
            onclick={() => d.choose('normal', fastDontAsk)}
            ><Mnemonic label={t('dialog.scan.normal')} /></button
          >
          {#if d.fastAvailable !== false}
            <button
              class={d.indexAvailable ? 'ghost' : 'primary'}
              onclick={() => d.choose('fast', fastDontAsk)}
            >
              <Mnemonic label={t('dialog.scan.fast')} />
            </button>
          {/if}
          {#if d.indexAvailable}
            <button class="primary" onclick={() => d.choose('index', fastDontAsk)}>
              <Mnemonic label={t('dialog.scan.index')} />
            </button>
          {/if}
        {:else}
          {#if d.kind === 'delete' && busy && delJob && delShowProgress && !d.onSettled}
            <button
              class="primary"
              data-testid="job-background"
              title={t('dialog.background.title')}
              onclick={() => deleteToBackground()}
            >
              <Mnemonic label={t('dialog.background')} />
            </button>
          {/if}
          <button class="primary danger" onclick={() => void submitDelete(d.paths)} disabled={busy}>
            {t(permanent ? 'dialog.delete.confirmPermanent' : 'dialog.delete.confirm')}
          </button>
        {/if}
      </div>
    {:else}
      <div class="actions">
        <button class="primary" onclick={() => dialogs.close()}>{t('common.ok')}</button>
      </div>
    {/if}
  </div>
{/if}

<style>
  .scrim {
    position: fixed;
    inset: 0;
    background: var(--scrim);
    z-index: 60;
    animation: fmFade 140ms ease-out;
  }
  .modal {
    position: fixed;
    left: 50%;
    top: 30%;
    transform: translateX(-50%);
    width: min(460px, 92vw);
    padding: 18px;
    border-radius: calc(var(--rl) + 2px);
    background: var(--elev);
    box-shadow: var(--shadow);
    z-index: 61;
    display: flex;
    flex-direction: column;
    gap: 10px;
    animation: fmUp 160ms cubic-bezier(0.2, 0.7, 0.2, 1);
  }
  h2 {
    margin: 0;
    font-size: calc(14px + var(--uiStep, 0px));
    font-weight: 600;
  }
  .path {
    margin: 0;
    font-size: calc(11px + var(--uiStep, 0px));
    color: var(--text3);
    word-break: break-all;
  }
  p {
    margin: 0;
    font-size: calc(12.5px + var(--uiStep, 0px));
    color: var(--text2);
  }
  input[type='text'],
  input:not([type]) {
    height: 30px;
    padding: 0 10px;
    border: 0;
    outline: 0;
    border-radius: var(--r);
    background: var(--bg);
    box-shadow: 0 0 0 1px var(--line2);
    color: var(--text);
    font-size: calc(13px + var(--uiStep, 0px));
  }
  input:focus-visible {
    box-shadow: 0 0 0 1.5px var(--accentLine);
  }
  .list {
    margin: 0;
    padding-left: 18px;
    font-size: calc(11.5px + var(--uiStep, 0px));
    color: var(--text2);
    max-height: 110px;
    overflow: auto;
  }
  .check {
    display: flex;
    gap: 8px;
    align-items: center;
    font-size: calc(12px + var(--uiStep, 0px));
    color: var(--text2);
  }
  .dim {
    color: var(--text3);
  }
  .error {
    color: var(--red);
    font-size: calc(12px + var(--uiStep, 0px));
    word-break: break-word;
  }
  .policies {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 16px;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 4px;
  }
  button {
    height: 28px;
    padding: 0 14px;
    border: 0;
    border-radius: var(--r);
    font-size: calc(12.5px + var(--uiStep, 0px));
    cursor: default;
  }
  .ghost {
    background: transparent;
    color: var(--text2);
  }
  .ghost:hover {
    background: var(--hover2);
    color: var(--text);
  }
  .primary {
    background: var(--accent);
    color: #fff;
    font-weight: 600;
  }
  .primary:hover {
    filter: brightness(1.08);
  }
  .primary.danger {
    background: var(--red);
  }
  button:disabled {
    opacity: 0.5;
  }
  .test-report {
    list-style: none;
    margin: 8px 0 0;
    padding: 0 4px 0 0;
    max-height: min(60vh, 480px);
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .test-report .tr {
    border: 1px solid var(--border, #d0d7de);
    border-radius: 6px;
    padding: 6px 8px;
  }
  .tr-head {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: baseline;
  }
  .tr-badge {
    font-weight: 600;
    white-space: nowrap;
  }
  .tr-meta {
    opacity: 0.7;
    font-size: 0.9em;
  }
  .tr-note,
  .tr-fail {
    margin: 4px 0 0;
    font-size: 0.9em;
  }
  .tr-fail {
    padding-left: 18px;
  }
  .job-bar {
    height: 8px;
    border-radius: 4px;
    background: var(--border, #d0d7de);
    overflow: hidden;
  }
  .job-fill {
    height: 100%;
    background: var(--accent, #0e7490);
    transition: width 120ms linear;
  }
  .job-fill.indeterminate {
    width: 35%;
    animation: jobSlide 1.1s ease-in-out infinite alternate;
  }
  @keyframes jobSlide {
    from {
      margin-left: 0;
    }
    to {
      margin-left: 65%;
    }
  }
  .job-meta {
    margin: 0;
    font-size: 0.9em;
    opacity: 0.75;
  }
</style>
