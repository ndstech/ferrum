/** FER-601: pure sorting and filtering of Recycle Bin entries. */
import type { RecycleEntry } from '../ipc/recycleBin';

export type RecycleSortKey = 'name' | 'location' | 'deleted' | 'size';

export interface RecycleSort {
  key: RecycleSortKey;
  dir: 1 | -1;
}

/** Newest deletion first. */
export const DEFAULT_SORT: RecycleSort = { key: 'deleted', dir: -1 };

/** Same column flips; a new column starts ascending, except date and size (largest first). */
export function nextSort(cur: RecycleSort, key: RecycleSortKey): RecycleSort {
  if (cur.key === key) return { key, dir: cur.dir === 1 ? -1 : 1 };
  return { key, dir: key === 'deleted' || key === 'size' ? -1 : 1 };
}

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

const compare: Record<RecycleSortKey, (a: RecycleEntry, b: RecycleEntry) => number> = {
  name: (a, b) => collator.compare(a.name, b.name),
  location: (a, b) => collator.compare(a.originalDir, b.originalDir),
  deleted: (a, b) => a.deletedMs - b.deletedMs,
  size: (a, b) => a.size - b.size,
};

/** Entries whose name or original location contains `filter` (case-insensitive), sorted. */
export function visibleEntries(
  entries: RecycleEntry[],
  filter: string,
  sort: RecycleSort,
): RecycleEntry[] {
  const needle = filter.trim().toLowerCase();
  const shown = needle
    ? entries.filter((e) => e.originalPath.toLowerCase().includes(needle))
    : entries.slice();
  const by = compare[sort.key];
  return shown.sort((a, b) => sort.dir * by(a, b) || collator.compare(a.name, b.name));
}
