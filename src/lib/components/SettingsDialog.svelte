<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import {
    ui,
    PALETTES,
    type Theme,
    type Density,
    type IconStyle,
    type IconTheme,
    type FontLevel,
    type TabWidth,
    PREVIEW_TEXT_LIMITS,
  } from '../uiState.svelte';
  import {
    COPY_BUFFER_MAX_KIB,
    COPY_BUFFER_MIN_KIB,
    COPY_THREAD_CHOICES,
    supportsPermissionPreservation,
  } from '../ipc/prefs';
  import {
    TERMINAL_CHOICES,
    handleShellError,
    openThirdPartyNotices,
    type TerminalChoice,
  } from '../ipc/shellOpen';
  import { dialog, parseMnemonic, roving } from '../dialogKit';
  import Mnemonic from './Mnemonic.svelte';
  import { LOCALES, LOCALE_NAMES, t, type MessageKey } from '../i18n/index.svelte';
  import { prefs } from '../stores/prefsStore.svelte';
  import { copyText } from '../clipboard';
  import { APP_NAME, BUILD_LABEL, BUILD_DETAIL } from '../version';
  import Icon from './Icon.svelte';
  import { ICON_THEMES } from '../fileIcon';
  import { activity } from '../stores/activityStore.svelte';
  import { activityPage } from '../stores/activityPageStore.svelte';
  import ActivityPrivacyControls from './ActivityPrivacyControls.svelte';
  import { isInTauri } from '../ipc/tauri';
  import { diskUsageCacheDelete, diskUsageCacheList } from '../ipc/diskUsage';
  import { sanitizeWarnHours } from '../ipc/prefs';
  import { formatSize } from '../format';
  import AiSettingsSection from './ai/AiSettingsSection.svelte';
  import HotlistSettingsSection from './HotlistSettingsSection.svelte';
  import RecentSettingsSection from './RecentSettingsSection.svelte';
  import IndexerSettingsSection from './IndexerSettingsSection.svelte';
  import ArchiveSettingsSection from './ArchiveSettingsSection.svelte';
  import UpdateSettingsSection from './UpdateSettingsSection.svelte';
  import {
    setShellIntegration,
    shellIntegrationStatus,
    type ShellIntegrationStatus,
  } from '../ipc/shellIntegration';

  let { onclose }: { onclose?: () => void } = $props();

  const themes: { value: Theme; label: MessageKey }[] = [
    { value: 'dark', label: 'settings.theme.dark' },
    { value: 'light', label: 'settings.theme.light' },
    { value: 'system', label: 'settings.theme.system' },
  ];
  const densities: { value: Density; label: MessageKey }[] = [
    { value: 'compact', label: 'settings.density.compact' },
    { value: 'comfortable', label: 'settings.density.comfortable' },
  ];
  const iconStyles: { value: IconStyle; label: MessageKey }[] = [
    { value: 'colored', label: 'settings.fileIcons.colored' },
    { value: 'monochrome', label: 'settings.fileIcons.monochrome' },
  ];
  const iconThemes: { value: IconTheme; label: string }[] = ICON_THEMES.map((name) => ({
    value: name,
    label: name,
  }));
  const fontLevels: { value: FontLevel; label: MessageKey }[] = [
    { value: 's', label: 'settings.font.s' },
    { value: 'm', label: 'settings.font.m' },
    { value: 'l', label: 'settings.font.l' },
    { value: 'xl', label: 'settings.font.xl' },
  ];

  // v3 layout: Appearance is the only functional category this phase; the
  // rest are honest placeholders (epic scope forbids expanding them).
  // FER-577 (B3): the translated `settings.cat.*` string carries the Alt+letter as `&X`. Every
  // letter is unique inside the dialog per language (i18n tests); the placeholders have none.
  // `label` stays the id of the category (`data-cat`) in every language.
  const categories: { label: string; active: boolean }[] = [
    { label: 'Appearance', active: true },
    { label: 'Tabs', active: true },
    { label: 'File Operations', active: true },
    { label: 'Keyboard Shortcuts', active: false },
    { label: 'Preview', active: true },
    { label: 'Hotlist', active: true },
    { label: 'Indexer', active: true },
    { label: 'Archive', active: true },
    { label: 'AI', active: true },
    { label: 'Network', active: false },
    { label: 'Advanced', active: false },
  ];
  const catMnemonic = (label: string) => t(`settings.cat.${label}` as MessageKey);
  const catName = (label: string) => {
    const parts = parseMnemonic(catMnemonic(label));
    return parts.before + (parts.key ?? '') + parts.after;
  };

  // FER-429: the categories are anchors into the one scrolling body. Clicking one scrolls to
  // its first row (marked `data-cat`); the highlight follows whatever section is at the top.
  let body: HTMLElement | undefined = $state();
  let currentCat = $state('Appearance');

  function catAnchors(): HTMLElement[] {
    return Array.from(body?.querySelectorAll<HTMLElement>('[data-cat]') ?? []);
  }

  function goCategory(label: string) {
    const target = catAnchors().find((el) => el.dataset.cat === label);
    if (!body || !target) return;
    const offset = target.getBoundingClientRect().top - body.getBoundingClientRect().top;
    body.scrollTo?.({ top: label === 'Appearance' ? 0 : body.scrollTop + offset - 6 });
    currentCat = label;
  }

  function trackCategory() {
    if (!body) return;
    const anchors = catAnchors();
    if (!anchors.length) return;
    const top = body.getBoundingClientRect().top;
    const atEnd = body.scrollTop + body.clientHeight >= body.scrollHeight - 2;
    let label = anchors[0].dataset.cat!;
    for (const el of anchors)
      if (el.getBoundingClientRect().top - top <= 24) label = el.dataset.cat!;
    currentCat = atEnd ? anchors[anchors.length - 1].dataset.cat! : label;
  }

  /** Decimal labels for the text-preview limits (100 KB .. 4 MB). */
  function limitLabel(bytes: number): string {
    return bytes >= 1_000_000 ? `${bytes / 1_000_000} MB` : `${bytes / 1000} KB`;
  }

  const conflictPolicies = [
    { value: 'ask', label: 'settings.conflict.ask' },
    { value: 'overwrite', label: 'settings.conflict.overwrite' },
    { value: 'skip', label: 'settings.conflict.skip' },
    { value: 'keepBoth', label: 'settings.conflict.keepBoth' },
  ] as const;
  const permissionsSupported = supportsPermissionPreservation(
    typeof navigator === 'undefined' ? 'unknown' : navigator.platform.toLowerCase(),
  );

  onMount(() => {
    if (isInTauri()) void activity.refresh().catch(() => undefined);
  });

  async function handleOpenNotices() {
    try {
      await openThirdPartyNotices();
    } catch (e) {
      handleShellError(t('settings.notices'), e);
    }
  }

  let copyBuildStatus = $state<'' | 'settings.copied' | 'settings.copyFailed'>('');
  let copyBuildTimer: ReturnType<typeof setTimeout> | undefined;

  async function handleCopyBuildInfo() {
    const ok = await copyText(BUILD_DETAIL);
    copyBuildStatus = ok ? 'settings.copied' : 'settings.copyFailed';
    clearTimeout(copyBuildTimer);
    copyBuildTimer = setTimeout(() => {
      copyBuildStatus = '';
    }, 1500);
  }

  onDestroy(() => {
    activityPage.cancelScope();
    clearTimeout(copyBuildTimer);
  });

  // FER-464: Disk usage scan cache (roots outside the index only).
  let cache = $state<{ count: number; bytes: number } | null>(null);
  const cacheSummary = $derived(
    !cache
      ? ''
      : cache.count === 0
        ? t('settings.cache.none')
        : t('settings.cache.summary', { count: cache.count, size: formatSize(cache.bytes) }),
  );
  async function refreshCacheSummary(): Promise<void> {
    const list = await diskUsageCacheList();
    const bytes = list.reduce((n, e) => n + e.sizeBytes, 0);
    cache = { count: list.length, bytes };
  }
  async function clearScanCache(): Promise<void> {
    await diskUsageCacheDelete();
    await refreshCacheSummary();
  }
  onMount(() => {
    if (isInTauri()) void refreshCacheSummary();
  });

  // FER-577: focus on open, Tab trap, focus return and the modalDepth gate come from
  // `use:dialog` (dialogKit.ts) instead of a hand-rolled copy.
  // FER-604: Ferrum as the default file manager (HKCU folder verb, read back from the registry).
  let shellStatus = $state<ShellIntegrationStatus>('off');
  let shellBusy = $state(false);
  let shellError = $state('');
  onMount(() => {
    void shellIntegrationStatus().then((s) => (shellStatus = s));
  });
  async function toggleShell(enabled: boolean): Promise<void> {
    shellBusy = true;
    shellError = '';
    try {
      shellStatus = await setShellIntegration(enabled);
    } catch (e) {
      shellError = String(e);
      shellStatus = await shellIntegrationStatus();
    } finally {
      shellBusy = false;
    }
  }

  const dialogOpts = { onEscape: () => onclose?.() };

  const CONTROLS =
    'button:not(:disabled),input:not(:disabled),select:not(:disabled),textarea:not(:disabled),a[href]';

  /** First control that sits after the category anchor in the scrolling body. */
  function firstControlAfter(label: string): HTMLElement | undefined {
    const anchor = catAnchors().find((el) => el.dataset.cat === label);
    if (!body || !anchor) return undefined;
    const inside = anchor.matches(CONTROLS) ? anchor : anchor.querySelector<HTMLElement>(CONTROLS);
    if (inside) return inside;
    return Array.from(body.querySelectorAll<HTMLElement>(CONTROLS)).find(
      (el) => anchor.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING,
    );
  }

  /** Ctrl+PageDown / Ctrl+PageUp: next / previous category, focus lands in its first control. */
  function stepCategory(by: 1 | -1) {
    const active = categories.filter((c) => c.active);
    const at = active.findIndex((c) => c.label === currentCat);
    const next = active[(at + by + active.length) % active.length];
    goCategory(next.label);
    firstControlAfter(next.label)?.focus();
  }

  function onModalKey(e: KeyboardEvent) {
    if (e.defaultPrevented) return;
    if (e.ctrlKey && !e.altKey && !e.shiftKey && (e.key === 'PageDown' || e.key === 'PageUp')) {
      e.preventDefault();
      stepCategory(e.key === 'PageDown' ? 1 : -1);
    }
  }

  /** ArrowRight on a category button: enter that category's first control. */
  function onCatKey(e: KeyboardEvent, label: string) {
    if (e.key !== 'ArrowRight' || e.ctrlKey || e.altKey || e.shiftKey) return;
    const target = firstControlAfter(label);
    if (!target) return;
    e.preventDefault();
    goCategory(label);
    target.focus();
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="scrim" onmousedown={() => onclose?.()}></div>
<div
  class="modal"
  role="dialog"
  aria-modal="true"
  aria-label={t('settings.title')}
  tabindex="-1"
  use:dialog={dialogOpts}
  onkeydown={onModalKey}
>
  <aside class="cats">
    <h2>{t('settings.title')}</h2>
    <nav
      aria-label={t('settings.categories')}
      use:roving={{ items: '.cat', orientation: 'vertical' }}
    >
      {#each categories as c (c.label)}
        <button
          class="cat"
          class:sel={c.label === currentCat}
          disabled={!c.active}
          title={catName(c.label)}
          aria-current={c.label === currentCat ? 'true' : undefined}
          onclick={() => goCategory(c.label)}
          onkeydown={(e) => onCatKey(e, c.label)}
        >
          <Mnemonic label={catMnemonic(c.label)} />
        </button>
      {/each}
    </nav>
    <div class="catFoot">
      <div class="buildLabelText" title={BUILD_DETAIL}>
        {APP_NAME} · {BUILD_LABEL}
      </div>
      <button type="button" class="copyBuildBtn" title={BUILD_DETAIL} onclick={handleCopyBuildInfo}>
        {t(copyBuildStatus || 'settings.copyBuild')}
      </button>
      <button
        type="button"
        class="copyBuildBtn"
        title={t('settings.noticesTitle')}
        onclick={handleOpenNotices}
      >
        {t('settings.notices')}
      </button>
    </div>
  </aside>

  <section class="panel">
    <header class="pHead">
      <div class="pTitle">
        <h3>{catName(currentCat)}</h3>
        <p>{t(`settings.catDesc.${currentCat}` as MessageKey)}</p>
      </div>
      <button class="icon" title={t('common.close')} onclick={() => onclose?.()}>
        <Icon name="close" size={11} />
      </button>
    </header>

    {#if prefs.saveError}
      <div class="saveError" role="status">
        {t('settings.saveError')}
      </div>
    {/if}

    <div class="body" bind:this={body} onscroll={trackCategory}>
      <div class="rowSplit" data-cat="Appearance">
        <div class="lbl">
          <div class="name">{t('settings.theme')}</div>
          <div class="desc">{t('settings.theme.desc')}</div>
        </div>
        <div
          class="segmented"
          role="radiogroup"
          aria-label={t('settings.theme')}
          tabindex="-1"
          use:roving
        >
          {#each themes as opt (opt.value)}
            <button
              role="radio"
              data-value={opt.value}
              tabindex={ui.theme === opt.value ? 0 : -1}
              aria-checked={ui.theme === opt.value}
              class:sel={ui.theme === opt.value}
              onclick={() => ui.setTheme(opt.value)}
            >
              {t(opt.label)}
            </button>
          {/each}
        </div>
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.language')}</div>
          <div class="desc">{t('settings.language.desc')}</div>
        </div>
        <div
          class="segmented"
          role="radiogroup"
          aria-label={t('settings.language')}
          tabindex="-1"
          use:roving
        >
          {#each LOCALES as code (code)}
            <button
              role="radio"
              data-value={code}
              lang={code}
              tabindex={ui.language === code ? 0 : -1}
              aria-checked={ui.language === code}
              class:sel={ui.language === code}
              onclick={() => (ui.language = code)}
            >
              {LOCALE_NAMES[code]}
            </button>
          {/each}
        </div>
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.colorTheme')}</div>
          <div class="desc">{t('settings.colorTheme.desc')}</div>
        </div>
        <div
          class="chips"
          role="radiogroup"
          aria-label={t('settings.colorTheme')}
          tabindex="-1"
          use:roving
        >
          {#each PALETTES as p (p.value)}
            <button
              role="radio"
              data-value={p.value}
              tabindex={ui.palette === p.value ? 0 : -1}
              aria-checked={ui.palette === p.value}
              class="chip"
              class:sel={ui.palette === p.value}
              onclick={() => {
                ui.palette = p.value;
              }}
            >
              <span class="dot" style:background={p.dot}></span>
              <span class="chipLabel">{p.label}</span>
              {#if ui.palette === p.value}
                <span class="checkMark" aria-hidden="true">✓</span>
              {/if}
            </button>
          {/each}
        </div>
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.density')}</div>
          <div class="desc">{t('settings.density.desc')}</div>
        </div>
        <div
          class="segmented"
          role="radiogroup"
          aria-label={t('settings.density')}
          tabindex="-1"
          use:roving
        >
          {#each densities as d (d.value)}
            <button
              role="radio"
              data-value={d.value}
              tabindex={ui.density === d.value ? 0 : -1}
              aria-checked={ui.density === d.value}
              class:sel={ui.density === d.value}
              onclick={() => {
                ui.density = d.value;
              }}
            >
              {t(d.label)}
            </button>
          {/each}
        </div>
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.iconTheme')}</div>
          <div class="desc">{t('settings.iconTheme.desc')}</div>
        </div>
        <div
          class="segmented"
          role="radiogroup"
          aria-label={t('settings.iconTheme')}
          tabindex="-1"
          use:roving
        >
          {#each iconThemes as i (i.value)}
            <button
              role="radio"
              data-value={i.value}
              tabindex={ui.iconTheme === i.value ? 0 : -1}
              aria-checked={ui.iconTheme === i.value}
              class:sel={ui.iconTheme === i.value}
              onclick={() => {
                ui.iconTheme = i.value;
              }}
            >
              {i.label}
            </button>
          {/each}
        </div>
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.fileIcons')}</div>
          <div class="desc">{t('settings.fileIcons.desc')}</div>
        </div>
        <div
          class="segmented"
          role="radiogroup"
          aria-label={t('settings.fileIcons')}
          tabindex="-1"
          use:roving
        >
          {#each iconStyles as i (i.value)}
            <button
              role="radio"
              data-value={i.value}
              tabindex={ui.iconStyle === i.value ? 0 : -1}
              aria-checked={ui.iconStyle === i.value}
              class:sel={ui.iconStyle === i.value}
              onclick={() => {
                ui.iconStyle = i.value;
              }}
            >
              {t(i.label)}
            </button>
          {/each}
        </div>
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.fontSize')}</div>
          <div class="desc">{t('settings.fontSize.desc')}</div>
        </div>
        <select
          class="fontSelect"
          aria-label={t('settings.fontSize')}
          value={ui.uiFontLevel}
          onchange={(e) => (ui.uiFontLevel = e.currentTarget.value as FontLevel)}
        >
          {#each fontLevels as f (f.value)}
            <option value={f.value}>{t(f.label)}</option>
          {/each}
        </select>
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.extensions')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          checked={ui.showExtensions}
          aria-label={t('settings.extensions')}
          onchange={(e) => (ui.showExtensions = (e.currentTarget as HTMLInputElement).checked)}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.hidden')}</div>
          <div class="desc">{t('settings.hidden.desc')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          checked={ui.showHidden}
          aria-label={t('settings.hidden')}
          onchange={(e) => (ui.showHidden = (e.currentTarget as HTMLInputElement).checked)}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.foldersFirst')}</div>
          <div class="desc">{t('settings.foldersFirst.desc')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          checked={ui.foldersFirst}
          aria-label={t('settings.foldersFirst')}
          onchange={(e) => (ui.foldersFirst = (e.currentTarget as HTMLInputElement).checked)}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.addressRow')}</div>
          <div class="desc">{t('settings.addressRow.desc')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          checked={ui.addressOwnRow}
          aria-label={t('settings.addressRow')}
          onchange={(e) => (ui.addressOwnRow = (e.currentTarget as HTMLInputElement).checked)}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.hoverPreview')}</div>
          <div class="desc">{t('settings.hoverPreview.desc')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          checked={ui.hoverPreview}
          aria-label={t('settings.hoverPreview')}
          onchange={(e) => (ui.hoverPreview = (e.currentTarget as HTMLInputElement).checked)}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.oneDrive')}</div>
          <div class="desc">{t('settings.oneDrive.desc')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          checked={ui.showOneDrivePlace}
          aria-label={t('settings.oneDrive')}
          onchange={(e) => (ui.showOneDrivePlace = (e.currentTarget as HTMLInputElement).checked)}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.linux')}</div>
          <div class="desc">{t('settings.linux.desc')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          checked={ui.showLinuxPlace}
          aria-label={t('settings.linux')}
          onchange={(e) => (ui.showLinuxPlace = (e.currentTarget as HTMLInputElement).checked)}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.defaultManager')}</div>
          <div class="desc">
            {t('settings.defaultManager.desc')}
            {#if shellStatus === 'partial'}
              <br />{t('settings.defaultManager.partial')}
            {/if}
            {#if shellError}<br /><span class="shellErr">{shellError}</span>{/if}
          </div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          checked={shellStatus === 'on'}
          disabled={shellBusy || !isInTauri()}
          aria-label={t('settings.defaultManager')}
          onchange={(e) => void toggleShell((e.currentTarget as HTMLInputElement).checked)}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.fastScan')}</div>
          <div class="desc">{t('settings.fastScan.desc')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          checked={ui.diskUsageFastOffer}
          aria-label={t('settings.fastScan')}
          onchange={(e) => (ui.diskUsageFastOffer = (e.currentTarget as HTMLInputElement).checked)}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.cacheWarn')}</div>
          <div class="desc">{t('settings.cacheWarn.desc')}</div>
        </div>
        <input
          class="numInput"
          type="number"
          min="1"
          max="8760"
          step="1"
          aria-label={t('settings.cacheWarn')}
          value={ui.diskUsageCacheWarnHours}
          onchange={(e) => {
            const el = e.currentTarget as HTMLInputElement;
            ui.diskUsageCacheWarnHours = sanitizeWarnHours(Math.round(Number(el.value)));
            el.value = String(ui.diskUsageCacheWarnHours);
          }}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.cache')}</div>
          <div class="desc">
            {t('settings.cache.desc')}
            {cacheSummary}
          </div>
        </div>
        <button class="privacyBtn" onclick={() => void clearScanCache()}>
          {t('settings.cache.clear')}
        </button>
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.terminal')}</div>
          <div class="desc">{t('settings.terminal.desc')}</div>
        </div>
        <div
          class="segmented"
          role="radiogroup"
          aria-label={t('settings.terminal')}
          tabindex="-1"
          use:roving
        >
          {#each TERMINAL_CHOICES as opt (opt.value)}
            <button
              role="radio"
              data-value={opt.value}
              tabindex={ui.terminal === opt.value ? 0 : -1}
              aria-checked={ui.terminal === opt.value}
              class:sel={ui.terminal === opt.value}
              onclick={() => (ui.terminal = opt.value as TerminalChoice)}
            >
              {opt.value === 'auto' ? t('settings.terminal.auto') : opt.label}
            </button>
          {/each}
        </div>
      </div>

      <div class="rowSplit" data-cat="Tabs">
        <div class="lbl">
          <div class="name">{t('settings.newTabs')}</div>
          <div class="desc">{t('settings.newTabs.desc')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          checked={ui.tabs.openNextToCurrent}
          aria-label={t('settings.newTabs')}
          onchange={(e) =>
            (ui.tabs.openNextToCurrent = (e.currentTarget as HTMLInputElement).checked)}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.restoreTabs')}</div>
          <div class="desc">{t('settings.restoreTabs.desc')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          checked={ui.tabs.restoreTabs}
          aria-label={t('settings.restoreTabs')}
          onchange={(e) => (ui.tabs.restoreTabs = (e.currentTarget as HTMLInputElement).checked)}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.middleClick')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          checked={ui.tabs.closeOnMiddleClick}
          aria-label={t('settings.middleClick')}
          onchange={(e) =>
            (ui.tabs.closeOnMiddleClick = (e.currentTarget as HTMLInputElement).checked)}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.tabWidth')}</div>
          <div class="desc">{t('settings.tabWidth.desc')}</div>
        </div>
        <div
          class="segmented"
          role="radiogroup"
          aria-label={t('settings.tabWidth')}
          tabindex="-1"
          use:roving
        >
          {#each [{ value: 'fit', label: 'settings.tabWidth.fit' }, { value: 'fixed', label: 'settings.tabWidth.fixed' }] as const as opt (opt.value)}
            <button
              role="radio"
              data-value={opt.value}
              tabindex={ui.tabs.tabWidth === opt.value ? 0 : -1}
              aria-checked={ui.tabs.tabWidth === opt.value}
              class:sel={ui.tabs.tabWidth === opt.value}
              onclick={() => (ui.tabs.tabWidth = opt.value as TabWidth)}
            >
              {t(opt.label)}
            </button>
          {/each}
        </div>
      </div>

      <div class="rowSplit" data-cat="File Operations">
        <div class="lbl">
          <div class="name">{t('settings.confirmDelete')}</div>
          <div class="desc">{t('settings.confirmDelete.desc')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          bind:checked={prefs.fileOperations.confirmBeforeDeleting}
          aria-label={t('settings.confirmDelete')}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.verify')}</div>
          <div class="desc">{t('settings.verify.desc')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          bind:checked={prefs.fileOperations.verifyAfterCopy}
          aria-label={t('settings.verify')}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.showQueue')}</div>
          <div class="desc">{t('settings.showQueue.desc')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          bind:checked={prefs.fileOperations.openQueueOnTransfer}
          aria-label={t('settings.showQueue')}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.buffer')}</div>
          <div class="desc">{COPY_BUFFER_MIN_KIB}–{COPY_BUFFER_MAX_KIB} KiB</div>
        </div>
        <input
          class="numInput"
          type="number"
          min={COPY_BUFFER_MIN_KIB}
          max={COPY_BUFFER_MAX_KIB}
          step="64"
          aria-label={t('settings.buffer')}
          bind:value={prefs.fileOperations.copyBufferKiB}
          onchange={(e) => {
            const value = Number((e.currentTarget as HTMLInputElement).value);
            prefs.fileOperations.copyBufferKiB = Math.min(
              COPY_BUFFER_MAX_KIB,
              Math.max(COPY_BUFFER_MIN_KIB, Number.isFinite(value) ? Math.round(value) : 1024),
            );
          }}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.threads')}</div>
          <div class="desc">{t('settings.threads.desc')}</div>
        </div>
        <select
          class="fontSelect"
          aria-label={t('settings.threads')}
          value={String(prefs.fileOperations.copyThreads)}
          onchange={(e) =>
            (prefs.fileOperations.copyThreads = Number(
              (e.currentTarget as HTMLSelectElement).value,
            ))}
        >
          {#each COPY_THREAD_CHOICES as n (n)}
            <option value={String(n)}>{n === 0 ? t('settings.threads.auto') : String(n)}</option>
          {/each}
        </select>
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.safeWrite')}</div>
          <div class="desc">{t('settings.safeWrite.desc')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          bind:checked={prefs.fileOperations.copySafeWrite}
          aria-label={t('settings.safeWrite')}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.priority')}</div>
          <div class="desc">{t('settings.priority.desc')}</div>
        </div>
        <select
          class="fontSelect"
          aria-label={t('settings.priority')}
          bind:value={prefs.fileOperations.copyPriority}
        >
          <option value="normal">{t('settings.priority.normal')}</option>
          <option value="background">{t('settings.priority.background')}</option>
        </select>
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.exists')}</div>
          <div class="desc">{t('settings.exists.desc')}</div>
        </div>
        <select
          class="fontSelect"
          aria-label={t('settings.exists')}
          bind:value={prefs.fileOperations.conflictPolicy}
        >
          {#each conflictPolicies as policy (policy.value)}
            <option value={policy.value}>{t(policy.label)}</option>
          {/each}
        </select>
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.timestamps')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          bind:checked={prefs.fileOperations.preserveTimestamps}
          aria-label={t('settings.timestamps')}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.permissions')}</div>
          <div class="desc">
            {t(
              permissionsSupported
                ? 'settings.permissions.desc'
                : 'settings.permissions.unsupported',
            )}
          </div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          bind:checked={prefs.fileOperations.preservePermissions}
          disabled={!permissionsSupported}
          aria-label={t('settings.permissions')}
        />
      </div>

      <div class="subHead" data-cat="Preview">
        <h3>{t('settings.preview')}</h3>
        <p>{t('settings.preview.desc')}</p>
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.previewOpen')}</div>
          <div class="desc">{t('settings.previewOpen.desc')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          checked={ui.preview.openOnLaunch}
          aria-label={t('settings.previewOpen')}
          onchange={(e) =>
            (ui.preview.openOnLaunch = (e.currentTarget as HTMLInputElement).checked)}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.previewMax')}</div>
          <div class="desc">{t('settings.previewMax.desc')}</div>
        </div>
        <div
          class="segmented"
          role="radiogroup"
          aria-label={t('settings.previewMax')}
          tabindex="-1"
          use:roving
        >
          {#each PREVIEW_TEXT_LIMITS as n (n)}
            <button
              role="radio"
              data-value={String(n)}
              tabindex={ui.preview.maxTextBytes === n ? 0 : -1}
              aria-checked={ui.preview.maxTextBytes === n}
              class:sel={ui.preview.maxTextBytes === n}
              onclick={() => (ui.preview.maxTextBytes = n)}
            >
              {limitLabel(n)}
            </button>
          {/each}
        </div>
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.syntax')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          checked={ui.preview.syntaxHighlight}
          aria-label={t('settings.syntax')}
          onchange={(e) =>
            (ui.preview.syntaxHighlight = (e.currentTarget as HTMLInputElement).checked)}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.autoplay')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          checked={ui.preview.autoplayVideo}
          aria-label={t('settings.autoplay')}
          onchange={(e) =>
            (ui.preview.autoplayVideo = (e.currentTarget as HTMLInputElement).checked)}
        />
      </div>

      <div class="rowSplit">
        <div class="lbl">
          <div class="name">{t('settings.metadata')}</div>
        </div>
        <input
          class="switch"
          type="checkbox"
          role="switch"
          checked={ui.preview.readMetadata}
          aria-label={t('settings.metadata')}
          onchange={(e) =>
            (ui.preview.readMetadata = (e.currentTarget as HTMLInputElement).checked)}
        />
      </div>
      {#if isInTauri() && activity.available}
        <div class="rowSplit actBlock">
          <div class="lbl">
            <div class="name">{t('settings.activity')}</div>
            <div class="desc">{t('settings.activity.desc')}</div>
          </div>
          <div class="actCol">
            <ActivityPrivacyControls />
            <button
              class="privacyBtn"
              onclick={() => {
                onclose?.();
                ui.activityOpen = true;
              }}
            >
              {t('settings.activity.open')}
            </button>
          </div>
        </div>
      {/if}
      <RecentSettingsSection />
      <HotlistSettingsSection />
      <IndexerSettingsSection />
      <ArchiveSettingsSection />
      <AiSettingsSection />
      <UpdateSettingsSection />
    </div>
  </section>
</div>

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
    top: 50%;
    transform: translate(-50%, -50%);
    width: min(960px, 94vw);
    max-height: min(86vh, 720px);
    border-radius: calc(var(--rl) + 2px);
    background: var(--elev);
    box-shadow: var(--shadow);
    z-index: 61;
    display: grid;
    grid-template-columns: 208px minmax(0, 1fr);
    overflow: hidden;
    animation: fmUp 160ms cubic-bezier(0.2, 0.7, 0.2, 1);
  }
  .cats {
    background: var(--pane);
    border-right: 1px solid var(--line);
    padding: 14px 10px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .cats h2 {
    margin: 0 6px 6px;
    font-size: calc(14px + var(--uiStep, 0px));
    font-weight: 600;
  }
  .cats nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .cat {
    border: 0;
    text-align: left;
    padding: 6px 8px;
    border-radius: var(--r);
    background: transparent;
    color: var(--text2);
    font: inherit;
    font-size: calc(12.5px + var(--uiStep, 0px));
    cursor: pointer;
  }
  .cat:disabled {
    cursor: default;
  }
  .cat:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  .cat:hover:not(:disabled) {
    background: var(--hover);
    color: var(--text);
  }
  .cat.sel {
    background: var(--accentSoft);
    color: var(--text);
    font-weight: 500;
  }
  .cat:disabled {
    color: var(--text3);
    opacity: 0.55;
  }
  .catFoot {
    margin-top: auto;
    font-size: 10.5px;
    color: var(--text3);
    padding: 0 8px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .buildLabelText {
    line-height: 1.35;
    word-break: break-word;
    font-family: 'Geist Mono', monospace;
  }
  .copyBuildBtn {
    align-self: flex-start;
    height: 22px;
    padding: 0 8px;
    border: 1px solid var(--line);
    border-radius: var(--r);
    background: transparent;
    color: var(--text3);
    font-size: 11px;
    cursor: default;
  }
  .copyBuildBtn:hover {
    background: var(--hover);
    color: var(--text2);
  }
  .panel {
    display: flex;
    flex-direction: column;
    min-width: 0;
    max-height: min(86vh, 720px);
  }
  .pHead {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 14px 16px 10px;
    border-bottom: 1px solid var(--line);
  }
  .pTitle h3 {
    margin: 0;
    font-size: calc(15px + var(--uiStep, 0px));
    font-weight: 600;
  }
  .pTitle p {
    margin: 2px 0 0;
    font-size: calc(12px + var(--uiStep, 0px));
    color: var(--text3);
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
    color: var(--text2);
  }
  .body {
    padding: 6px 16px 16px;
    overflow: auto;
    display: flex;
    flex-direction: column;
  }
  .rowSplit {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 10px 0;
    border-bottom: 1px solid var(--line);
  }
  .rowSplit:last-child {
    border-bottom: 0;
  }
  .lbl {
    min-width: 0;
    flex: 1 1 240px;
  }
  .name {
    font-size: calc(13px + var(--uiStep, 0px));
    color: var(--text);
  }
  .desc {
    font-size: calc(11.5px + var(--uiStep, 0px));
    color: var(--text3);
    margin-top: 2px;
  }
  .sectionSub {
    font-size: 11.5px;
    color: var(--text3);
    margin: -4px 0 8px;
  }
  /* FER-396: Preview sub-section header inside the shared body. */
  .subHead {
    margin: 18px 0 4px;
  }
  .subHead h3 {
    margin: 0;
    font-size: calc(14px + var(--uiStep, 0px));
    font-weight: 600;
    color: var(--text);
  }
  .subHead p {
    margin: 2px 0 0;
    font-size: calc(12px + var(--uiStep, 0px));
    color: var(--text3);
  }
  /* FER-395: the Tabs section stacks several checks and one group. */
  section .check + .check,
  section .check + .segmented,
  .tabWidth {
    margin-top: 8px;
  }
  .segmented {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 2px;
    padding: 2px;
    border-radius: var(--r);
    background: var(--hover);
    box-shadow: inset 0 0 0 1px var(--line);
  }
  .segmented button {
    border: 0;
    padding: 5px 10px;
    border-radius: calc(var(--r) - 1px);
    background: transparent;
    color: var(--text3);
    font: inherit;
    font-size: calc(12.5px + var(--uiStep, 0px));
    cursor: default;
    white-space: nowrap;
  }
  .segmented button:hover {
    color: var(--text2);
    background: var(--hover2);
  }
  .segmented button.sel {
    background: var(--elev);
    color: var(--text);
    box-shadow: var(--tabShadow);
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 6px;
    max-width: 320px;
  }
  .chip {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 5px 9px;
    border: 0;
    border-radius: var(--r);
    background: var(--hover);
    color: var(--text2);
    font: inherit;
    font-size: calc(12px + var(--uiStep, 0px));
    cursor: default;
    box-shadow: inset 0 0 0 1px var(--line);
  }
  .privacyBtn {
    margin-top: 8px;
    height: 26px;
    padding: 0 10px;
    border: 1px solid var(--line);
    border-radius: var(--r);
    background: transparent;
    color: var(--text2);
    font-size: calc(12px + var(--uiStep, 0px));
    cursor: default;
  }
  .privacyBtn:hover:not(:disabled) {
    background: var(--hover);
  }
  .actBlock {
    align-items: flex-start;
  }
  .actCol {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    min-width: 0;
  }
  .chip:hover {
    background: var(--hover2);
    color: var(--text);
  }
  .chip.sel {
    background: var(--accentSoft);
    color: var(--text);
    box-shadow: inset 0 0 0 1px var(--accentLine);
  }
  .chip .dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    flex: none;
  }
  .chipLabel {
    white-space: nowrap;
  }
  .checkMark {
    color: var(--accentInk);
    font-weight: 600;
  }
  .numInput {
    width: 90px;
    padding: 5px 7px;
    border: 1px solid var(--line);
    border-radius: var(--r);
    background: var(--hover);
    color: var(--text);
    font: inherit;
    font-size: calc(12.5px + var(--uiStep, 0px));
  }
  .fontSelect {
    font: inherit;
    font-size: calc(12.5px + var(--uiStep, 0px));
    color: var(--text);
    background: var(--hover);
    border: 0;
    border-radius: var(--r);
    padding: 5px 8px;
    box-shadow: inset 0 0 0 1px var(--line);
  }
  .switch {
    appearance: none;
    width: 34px;
    height: 20px;
    flex: none;
    border-radius: 10px;
    background: var(--hover2);
    box-shadow: inset 0 0 0 1px var(--line);
    position: relative;
    cursor: default;
    transition: background 120ms;
    margin: 0;
  }
  .switch::after {
    content: '';
    position: absolute;
    top: 2px;
    left: 2px;
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: var(--text2);
    transition:
      transform 120ms,
      background 120ms;
  }
  .switch:checked {
    background: var(--accentSoft);
    box-shadow: inset 0 0 0 1px var(--accentLine);
  }
  .switch:checked::after {
    transform: translateX(14px);
    background: var(--accent);
  }
  .saveError {
    margin: 10px 16px 0;
    padding: 8px 10px;
    border-radius: var(--r);
    background: var(--redSoft);
    color: var(--redInk);
    font-size: calc(12.5px + var(--uiStep, 0px));
    box-shadow: inset 0 0 0 1px color-mix(in oklch, var(--red) 35%, transparent);
  }
  @keyframes fmFade {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
    }
  }
  @keyframes fmUp {
    from {
      opacity: 0;
      transform: translate(-50%, calc(-50% + 8px));
    }
    to {
      opacity: 1;
      transform: translate(-50%, -50%);
    }
  }
  .shellErr {
    color: var(--red);
  }
</style>
