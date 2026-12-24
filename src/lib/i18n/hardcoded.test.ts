/**
 * FER-610: lint for translated surfaces. A label written directly in one of these files would stay
 * English in Indonesian: add a key to `en.ts` and `id.ts` and use `t()` instead.
 */
import { describe, expect, it } from 'vitest';
import { parse } from 'svelte/compiler';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { en } from './en';

const components = [
  'ActivityDisclosure',
  'ActivityPrivacyControls',
  'AddressBar',
  'ArchiveSettingsSection',
  'CommandPalette',
  'ContextMenu',
  'CopyControls',
  'DevicesSection',
  'Dialogs',
  'DrivesSection',
  'ExtraPlacesSection',
  'FileGrid',
  'FileList',
  'FilePane',
  'HistoryMenu',
  'HotlistSettingsSection',
  'IndexerSettingsSection',
  'Keybar',
  'MenuBar',
  'OpsPanel',
  'PaneStatusBar',
  'PaneToolbar',
  'PropertiesDialog',
  'RecentSettingsSection',
  'RecycleBinPage',
  'SearchPanel',
  'SearchWindow',
  'SettingsDialog',
  'Sidebar',
  'SplitDivider',
  'TabStrip',
  'Titlebar',
  'TreeSidebar',
  'UpdateNotice',
  'UpdateSettingsSection',
].map((name) => `components/${name}.svelte`);

const modules = [
  'actions.ts',
  'btm.ts',
  'deleteResult.ts',
  'driveDisplay.ts',
  'navigation.ts',
  'ipc/shellOpen.ts',
  'stores/branchStore.svelte.ts',
  'stores/codecsStore.svelte.ts',
  'stores/dialogStore.svelte.ts',
  'stores/fileClipboard.ts',
  'stores/propertiesStore.svelte.ts',
  'stores/recentView.svelte.ts',
  'stores/searchStore.svelte.ts',
  'stores/shellStore.svelte.ts',
  'stores/updateStore.svelte.ts',
];

/** Product names, key names and ids that are written the same in every language. */
const allowed = new Set([
  'Ctrl',
  'MB →',
  'KiB',
  '*.txt; report-??.csv',
  'selection.json',
  'Windows Terminal',
  'Command Prompt',
  'PowerShell',
  'Auto', // shown as `settings.terminal.auto`
  // thrown only when the frontend runs in a plain browser during development
  'Launching applications requires the desktop app (not browser dev)',
  'FerrumIndexer',
  'net',
  'GB', // unit
  'Ferrum',
  'Ctrl K',
  'esc',
  // example paths
  'C:\\Program Files\\WinRAR\\Rar.exe',
  'D:\\Drive\\hotlist.json',
  // ids of settings categories (`data-cat`) and menu groups, translated where they are shown
  'Appearance',
  'Tabs',
  'File Operations',
  'Keyboard Shortcuts',
  'Preview',
  'Hotlist',
  'Indexer',
  'Archive',
  'AI',
  'Network',
  'Advanced',
  'Files',
  'Mark',
  'Commands',
  'View',
  'Sort',
  'Show',
]);

const LABEL_ATTRIBUTES = new Set(['title', 'aria-label', 'placeholder', 'label', 'alt']);
const hasWord = (s: string) => /[A-Za-z]{2,}/.test(s);

type Node = Record<string, unknown> & { type?: string };

/** String literals an expression can put on screen (arguments of `t()` are keys, not text). */
function literals(node: unknown, out: string[]): void {
  if (Array.isArray(node)) return node.forEach((n) => literals(n, out));
  if (!node || typeof node !== 'object') return;
  const n = node as Node;
  if (n.type === 'CallExpression') return;
  if (n.type === 'BinaryExpression' && n.operator !== '+') return;
  if (n.type === 'MemberExpression') return;
  if (n.type === 'ConditionalExpression') {
    literals(n.consequent, out);
    return literals(n.alternate, out);
  }
  const text =
    n.type === 'Literal'
      ? n.value
      : n.type === 'TemplateElement'
        ? (n.value as { cooked: string }).cooked
        : undefined;
  if (typeof text === 'string' && /[A-Z]|\s/.test(text)) out.push(text);
  for (const value of Object.values(n)) literals(value, out);
}

function markupStrings(node: unknown, out: string[]): void {
  if (Array.isArray(node)) return node.forEach((n) => markupStrings(n, out));
  if (!node || typeof node !== 'object') return;
  const n = node as Node;
  if (n.type === 'Text') out.push(String(n.data));
  else if (n.type === 'ExpressionTag') literals(n.expression, out);
  else if (String(n.type).endsWith('Directive')) return;
  else if (n.type === 'Attribute') {
    if (LABEL_ATTRIBUTES.has(String(n.name))) markupStrings(n.value, out);
  } else {
    for (const value of Object.values(n)) markupStrings(value, out);
  }
}

/** `title: 'x'`, `message: \`x\``, `toast.show('x')` and friends in script code. */
function scriptStrings(source: string): string[] {
  const found: string[] = [];
  const pattern =
    /(?:\b(?:title|message|label|confirmLabel|note|summary|placeholder|sub|badge):\s*|toast\.show\(\s*)(['"`])((?:\\.|(?!\1)[^\\])*)\1/g;
  for (const match of source.matchAll(pattern)) found.push(match[2].replace(/\$\{[^}]*\}/g, ''));
  return found;
}

const read = (file: string) => readFileSync(resolve(process.cwd(), 'src/lib', file), 'utf8');
const offending = (list: string[]) =>
  list.map((s) => s.trim()).filter((s) => hasWord(s) && !allowed.has(s) && !(s in en));

describe('translated surfaces have no hard-coded label', () => {
  it.each(components)('%s', (file) => {
    const source = read(file);
    const ast = parse(source, { modern: true });
    const found: string[] = [];
    markupStrings(ast.fragment, found);
    for (const block of source.matchAll(/<script[^>]*>([\s\S]*?)<\/script>/g)) {
      found.push(...scriptStrings(block[1]));
    }
    expect(offending(found)).toEqual([]);
  });

  it.each(modules)('%s', (file) => {
    expect(offending(scriptStrings(read(file)))).toEqual([]);
  });

  it('catches a new hard-coded label', () => {
    const found: string[] = [];
    markupStrings(
      parse('<button title="Do it">{busy ? "Working now" : t("a.b")}</button>Plain words', {
        modern: true,
      }).fragment,
      found,
    );
    expect(offending(found)).toEqual(['Do it', 'Working now', 'Plain words']);
    expect(offending(scriptStrings("x({ title: 'Oh no' })"))).toEqual(['Oh no']);
  });
});
