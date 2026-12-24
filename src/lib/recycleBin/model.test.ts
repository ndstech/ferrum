import { describe, expect, it } from 'vitest';
import { DEFAULT_SORT, nextSort, visibleEntries } from './model';
import type { RecycleEntry } from '../ipc/recycleBin';

const entry = (name: string, dir: string, deletedMs: number, size: number): RecycleEntry => ({
  id: name,
  name,
  originalDir: dir,
  originalPath: `${dir}\\${name}`,
  deletedMs,
  size,
  isDir: false,
});

const rows = [
  entry('b10.txt', 'C:\\docs', 2, 30),
  entry('b2.txt', 'D:\\work', 3, 10),
  entry('a.txt', 'C:\\zoo', 1, 20),
];
const names = (r: RecycleEntry[]) => r.map((e) => e.name);

describe('recycle bin list model', () => {
  it('sorts newest first by default and by each column', () => {
    expect(names(visibleEntries(rows, '', DEFAULT_SORT))).toEqual(['b2.txt', 'b10.txt', 'a.txt']);
    expect(names(visibleEntries(rows, '', { key: 'name', dir: 1 }))).toEqual([
      'a.txt',
      'b2.txt',
      'b10.txt',
    ]);
    expect(names(visibleEntries(rows, '', { key: 'location', dir: 1 }))).toEqual([
      'b10.txt',
      'a.txt',
      'b2.txt',
    ]);
    expect(names(visibleEntries(rows, '', { key: 'size', dir: -1 }))).toEqual([
      'b10.txt',
      'a.txt',
      'b2.txt',
    ]);
  });

  it('filters by name or original location, ignoring case', () => {
    expect(names(visibleEntries(rows, ' B1 ', DEFAULT_SORT))).toEqual(['b10.txt']);
    expect(names(visibleEntries(rows, 'd:\\WORK', DEFAULT_SORT))).toEqual(['b2.txt']);
    expect(visibleEntries(rows, 'nothing', DEFAULT_SORT)).toEqual([]);
  });

  it('flips the same column and picks a direction for a new one', () => {
    expect(nextSort(DEFAULT_SORT, 'deleted')).toEqual({ key: 'deleted', dir: 1 });
    expect(nextSort(DEFAULT_SORT, 'name')).toEqual({ key: 'name', dir: 1 });
    expect(nextSort(DEFAULT_SORT, 'size')).toEqual({ key: 'size', dir: -1 });
  });
});
