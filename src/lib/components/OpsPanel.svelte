<script lang="ts">
  import { t, type MessageKey } from '../i18n/index.svelte';
  import Icon from './Icon.svelte';
  import CopyControls from './CopyControls.svelte';
  import Mnemonic from './Mnemonic.svelte';
  import { dialog } from '../dialogKit';
  import { ops, pctOf } from '../stores/opsStore.svelte';
  import { jobs, jobPercent, isJobActive, type Job } from '../stores/jobsStore.svelte';
  import { tick } from 'svelte';
  import {
    detailLine,
    durationMsOf,
    failureCount,
    formatDuration,
    isRetryable,
    splitBtm,
  } from '../btm';
  import type { OperationId, OperationProgress } from '../ipc/types';
  import { SvelteSet } from 'svelte/reactivity';

  const stateLabel: Record<string, MessageKey> = {
    queued: 'queue.state.queued',
    running: 'queue.state.running',
    paused: 'queue.state.paused',
    completed: 'queue.state.completed',
    failed: 'queue.state.failed',
    cancelled: 'queue.state.cancelled',
  };

  // No pause/resume control: engines expose no safe checkpoints (D14) —
  // restart semantics are "retry from scratch", so a pause button would lie.
  const view = $derived(splitBtm(ops.all));
  const hasFinished = $derived(
    ops.all.some(
      (o) => o.state === 'completed' || o.state === 'failed' || o.state === 'cancelled',
    ) || jobs.hasFinished,
  );
  const jobState: Record<Job['state'], MessageKey> = {
    running: 'queue.job.running',
    needsInput: 'queue.job.needsInput',
    queued: 'queue.job.queued',
    cancelling: 'queue.job.cancelling',
    done: 'queue.job.done',
    failed: 'queue.job.failed',
    canceled: 'queue.job.canceled',
  };
  const kindLabel: Record<Job['kind'], MessageKey> = {
    pack: 'queue.kind.pack',
    extract: 'queue.kind.extract',
    test: 'queue.kind.test',
    verify: 'queue.kind.verify',
    delete: 'queue.kind.delete',
  };

  /** FER-578: the row's main action - answer a held prompt, or read a finished job's result.
   *  The panel closes first so the dialog is not stacked over it. */
  async function jobPrimary(job: Job) {
    const run =
      job.state === 'needsInput'
        ? () => jobs.openPrompt(job)
        : job.result
          ? () => jobs.openResult(job)
          : null;
    if (!run) return;
    ops.panelOpen = false;
    await tick();
    run();
  }

  /** Remove a finished row and keep the keyboard inside the panel: focus goes to the neighbour
   *  row (or the panel itself when none is left), never to the body. */
  async function dismissJob(job: Job) {
    const rows = Array.from(panelEl?.querySelectorAll<HTMLElement>('.job') ?? []);
    const at = rows.findIndex((r) => r.dataset.jobId === job.id);
    jobs.remove(job);
    await tick();
    const left = Array.from(panelEl?.querySelectorAll<HTMLElement>('.job') ?? []);
    const next = left[Math.min(Math.max(at, 0), left.length - 1)];
    (next ?? panelEl)?.focus();
  }

  function jobKey(e: KeyboardEvent, job: Job) {
    if (e.target !== e.currentTarget) return;
    if (e.key === 'Enter') {
      e.preventDefault();
      void jobPrimary(job);
    } else if ((e.key === 'Delete' || e.key === 'Backspace') && !isJobActive(job)) {
      e.preventDefault();
      void dismissJob(job);
    }
  }
  const expanded = new SvelteSet<OperationId>();

  function toggleDetail(id: OperationId) {
    if (expanded.has(id)) expanded.delete(id);
    else expanded.add(id);
  }

  function retry(op: OperationProgress) {
    void ops.retry(op.operationId);
  }

  // FER-577: the panel is a modal. Esc and Alt+B (its own opener, muted globally while a modal
  // is open) close it; focus starts on the first job so the arrows work immediately.
  // FER-577 (N8): queries are scoped to THIS panel node (not the document), captured by the
  // `grab` action, which runs before `use:dialog` asks for the initial focus.
  let panelEl: HTMLElement | undefined;
  function grab(node: HTMLElement) {
    panelEl = node;
    return {
      destroy() {
        if (panelEl === node) panelEl = undefined;
      },
    };
  }
  // FER-611: a panel opened by a starting transfer is passive: it leaves the keyboard focus on
  // the pane (the initial target is whatever is already focused) and does not mute shortcuts.
  // The block below is keyed on the mode, so these options are read once per mount.
  function makeDialogOpts() {
    const passive = ops.panelPassive;
    return {
      onEscape: () => (ops.panelOpen = false),
      modal: !passive,
      initial: () =>
        passive
          ? document.activeElement instanceof HTMLElement
            ? document.activeElement
            : document.body
          : (panelEl?.querySelector<HTMLElement>('.job') ??
            panelEl?.querySelector<HTMLElement>('button:not([disabled])')),
    };
  }

  function onPanelKey(e: KeyboardEvent) {
    if (e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey && e.key.toLowerCase() === 'b') {
      e.preventDefault();
      e.stopPropagation();
      ops.panelOpen = false;
      return;
    }
    // Arrows walk the job cards (they are not tab stops, only the first control is).
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp' && e.key !== 'Home' && e.key !== 'End') return;
    const target = e.target;
    if (target instanceof HTMLElement && target.closest('select,input,textarea')) return;
    const jobs = Array.from((e.currentTarget as HTMLElement).querySelectorAll<HTMLElement>('.job'));
    if (jobs.length === 0) return;
    const at = jobs.findIndex((j) => j === target || j.contains(target as Node));
    e.preventDefault();
    const next =
      e.key === 'Home'
        ? 0
        : e.key === 'End'
          ? jobs.length - 1
          : Math.max(0, Math.min(jobs.length - 1, at + (e.key === 'ArrowDown' ? 1 : -1)));
    jobs[next].focus();
  }
</script>

{#if ops.panelOpen}
  {#key ops.panelPassive}
    {#if !ops.panelPassive}
      <div class="scrim" onmousedown={() => (ops.panelOpen = false)}></div>
    {/if}
    <aside
      class="panel"
      role="dialog"
      aria-modal={ops.panelPassive ? 'false' : 'true'}
      aria-label={t('queue.title')}
      tabindex="-1"
      use:grab
      use:dialog={makeDialogOpts()}
      onkeydown={onPanelKey}
    >
      <header>
        <Icon name="queue" size={15} />
        <span class="title">{t('queue.title')}</span>
        {#if hasFinished}
          <button
            class="ghost"
            onclick={() => {
              jobs.clearFinished();
              void ops.clearFinished();
            }}
          >
            <Mnemonic label={t('queue.clear')} />
          </button>
        {/if}
        <button class="icon" title={t('queue.collapse')} onclick={() => (ops.panelOpen = false)}>
          <Icon name="close" size={11} />
        </button>
      </header>

      {#if jobs.docked.length > 0}
        <div class="sectionLabel">{t('queue.jobs')}</div>
        <div class="list" data-testid="jobs-list">
          {#each jobs.docked as job (job.id)}
            {@const pct = jobPercent(job)}
            <div
              class="job"
              class:done={!isJobActive(job)}
              tabindex="-1"
              data-testid="bg-job"
              data-job-id={job.id}
              data-state={job.state}
              onkeydown={(e) => jobKey(e, job)}
            >
              <div class="row1">
                <span class="kind"
                  >{t(kindLabel[job.kind])}{job.position ? ` (${job.position})` : ''}</span
                >
                <span class="name mono" title={job.subject}>{job.subject}</span>
                <span class="pct mono">{pct === null ? '' : `${pct}%`}</span>
              </div>
              <div
                class="bar"
                role="progressbar"
                aria-label={t('queue.progress', { name: t(kindLabel[job.kind]) })}
                aria-valuemin="0"
                aria-valuemax="100"
                aria-valuenow={pct ?? undefined}
              >
                <div
                  class="fill"
                  class:indeterminate={pct === null && isJobActive(job)}
                  style:width={pct === null && !isJobActive(job)
                    ? '100%'
                    : pct === null
                      ? undefined
                      : `${pct}%`}
                ></div>
              </div>
              {#if job.state === 'running' && job.currentMember}
                <div class="name mono">{job.currentMember}</div>
              {/if}
              {#if job.summary}
                <div class="jobSummary" class:errorText={job.state === 'failed'}>{job.summary}</div>
              {/if}
              <div class="row2">
                <span>{t(jobState[job.state])}</span>
                <span class="rowActions">
                  {#if job.state === 'needsInput'}
                    <button class="ghost" onclick={() => void jobPrimary(job)}>
                      {job.prompt?.label ?? t('queue.respond')}…
                    </button>
                  {/if}
                  {#if isJobActive(job)}
                    <button
                      class="ghost danger"
                      disabled={job.state === 'cancelling'}
                      onclick={() => jobs.cancel(job)}>{t('common.cancel')}</button
                    >
                  {:else}
                    {#if job.result}
                      <button class="ghost" onclick={() => void jobPrimary(job)}>
                        {job.result.label}
                      </button>
                    {/if}
                    <button class="ghost" onclick={() => void dismissJob(job)}
                      >{t('queue.dismiss')}</button
                    >
                  {/if}
                </span>
              </div>
            </div>
          {/each}
        </div>
        {#if ops.all.length > 0}
          <div class="sectionLabel">{t('queue.transfers')}</div>
        {/if}
      {/if}

      {#if ops.all.length === 0 && jobs.docked.length === 0}
        <div class="empty">
          <p>{t('queue.empty')}</p>
          <button class="ghost" onclick={() => void ops.enqueueDummy(1500)}>
            {t('queue.dummy')}
          </button>
        </div>
      {:else if ops.all.length > 0}
        <div class="list">
          {#each view.active as op (op.operationId)}
            <div class="job" tabindex="-1">
              <div class="row1">
                <span class="kind">{t(`queue.op.${op.kind}`)}</span>
                <span class="name mono">{detailLine(op)}</span>
                <span class="pct mono">{Math.round(pctOf(op))}%</span>
              </div>
              <div class="bar"><div class="fill" style:width="{pctOf(op)}%"></div></div>
              {#if op.state === 'running' && ops.copyControlOf(op.operationId)}
                <CopyControls control={ops.copyControlOf(op.operationId)!} />
              {/if}
              <div class="row2">
                <span>{t(stateLabel[op.state])}</span>
                <button class="ghost danger" onclick={() => void ops.cancel(op.operationId)}>
                  {t('common.cancel')}
                </button>
              </div>
            </div>
          {/each}
          {#if view.active.length > 0 && view.history.length > 0}
            <div class="sectionLabel">{t('queue.history')}</div>
          {/if}
          {#each view.history as op (op.operationId)}
            <div class="job done" tabindex="-1">
              <div class="row1">
                <span class="kind">{t(`queue.op.${op.kind}`)}</span>
                <span class="name mono">{detailLine(op)}</span>
                <span class="pct mono"
                  >{op.state === 'failed'
                    ? t('queue.failedShort')
                    : op.state === 'cancelled'
                      ? t('queue.stoppedShort')
                      : '100%'}</span
                >
              </div>
              <div class="bar"><div class="fill" style:width="100%"></div></div>
              <div class="row2">
                <span>
                  {t(stateLabel[op.state])}{#if durationMsOf(op) !== null}
                    · {formatDuration(durationMsOf(op)!)}
                  {/if}
                </span>
                <span class="rowActions">
                  {#if failureCount(op) > 0}
                    <button class="ghost" onclick={() => toggleDetail(op.operationId)}>
                      {expanded.has(op.operationId) ? t('queue.hide') : t('queue.details')} ({failureCount(
                        op,
                      )})
                    </button>
                  {/if}
                  {#if isRetryable(op)}
                    <button class="ghost" onclick={() => retry(op)}>{t('queue.retry')}</button>
                  {/if}
                </span>
              </div>
              {#if op.error}
                <div class="errorText" title={op.error}>{op.error}</div>
              {/if}
              {#if expanded.has(op.operationId) && failureCount(op) > 0}
                <ul class="failures">
                  {#each op.failures ?? [] as f, i (`${i}:${f.path}`)}
                    <li>
                      <span class="mono path">{f.path}</span>
                      <span class="why">{f.message}</span>
                    </li>
                  {/each}
                </ul>
              {/if}
            </div>
          {/each}
        </div>
      {/if}
    </aside>
  {/key}
{/if}

<style>
  .scrim {
    position: fixed;
    inset: 0;
    z-index: 30;
  }
  .panel {
    position: fixed;
    right: 8px;
    bottom: 40px;
    width: 372px;
    max-height: 60vh;
    display: flex;
    flex-direction: column;
    border-radius: var(--rl);
    background: var(--elev);
    box-shadow: var(--shadow);
    overflow: hidden;
    animation: fmUp 180ms cubic-bezier(0.2, 0.7, 0.2, 1);
    z-index: 31;
  }
  header {
    height: 38px;
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 6px 0 12px;
    color: var(--accentInk);
  }
  .title {
    flex: 1;
    font-size: calc(12.5px + var(--uiStep, 0px));
    font-weight: 600;
    color: var(--text);
  }
  .ghost {
    border: 0;
    background: transparent;
    color: var(--text2);
    font-size: calc(11.5px + var(--uiStep, 0px));
    padding: 3px 7px;
    border-radius: var(--r);
    cursor: default;
  }
  .ghost:hover {
    background: var(--hover2);
    color: var(--text);
  }
  .ghost.danger:hover {
    color: var(--red);
  }
  .icon {
    width: 24px;
    height: 24px;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: var(--r);
    background: transparent;
    color: var(--text3);
    cursor: default;
  }
  .icon:hover {
    background: var(--hover2);
    color: var(--text);
  }
  .empty {
    padding: 20px;
    text-align: center;
    font-size: calc(12.5px + var(--uiStep, 0px));
    color: var(--text3);
    display: flex;
    flex-direction: column;
    gap: 10px;
    align-items: center;
  }
  .list {
    overflow: auto;
  }
  .sectionLabel {
    padding: 6px 12px 2px;
    font-size: calc(10.5px + var(--uiStep, 0px));
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--text3);
  }
  .job:focus-visible {
    outline: 1.5px solid var(--accentLine);
    outline-offset: -2px;
  }
  .job {
    display: flex;
    flex-direction: column;
    gap: 7px;
    padding: 10px 12px;
    border-top: 1px solid var(--line);
  }
  .job.done {
    opacity: 0.75;
  }
  .row1 {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }
  .kind {
    font-size: calc(11px + var(--uiStep, 0px));
    font-weight: 600;
    text-transform: capitalize;
    color: var(--accentInk);
    flex: none;
  }
  .name {
    flex: 1;
    min-width: 0;
    font-size: calc(11px + var(--uiStep, 0px));
    color: var(--text3);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .pct {
    font-size: calc(12px + var(--uiStep, 0px));
    color: var(--text2);
    flex: none;
  }
  .bar {
    height: 4px;
    border-radius: 2px;
    background: var(--line2);
    overflow: hidden;
  }
  .fill.indeterminate {
    width: 35%;
    animation: slide 1.1s ease-in-out infinite alternate;
  }
  @keyframes slide {
    from {
      margin-left: 0;
    }
    to {
      margin-left: 65%;
    }
  }
  .jobSummary {
    font-size: calc(11px + var(--uiStep, 0px));
    color: var(--text2);
    overflow-wrap: anywhere;
  }
  .fill {
    height: 100%;
    background: var(--accent);
    border-radius: 2px;
    transition: width 200ms linear;
  }
  .job.done .fill {
    background: var(--bar);
  }
  .row2 {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: calc(11px + var(--uiStep, 0px));
    color: var(--text3);
  }
  .rowActions {
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .errorText {
    font-size: calc(11px + var(--uiStep, 0px));
    color: var(--red);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .failures {
    margin: 0;
    padding: 4px 0 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .failures li {
    display: flex;
    flex-direction: column;
    font-size: calc(11px + var(--uiStep, 0px));
    gap: 1px;
  }
  .failures .path {
    color: var(--text2);
    word-break: break-all;
  }
  .failures .why {
    color: var(--text3);
  }
  @keyframes fmUp {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
    to {
      opacity: 1;
      transform: none;
    }
  }
</style>
