import { describe, expect, it } from 'vitest';
import { canViewInApp } from './imageViewerStore.svelte';

describe('canViewInApp', () => {
  it('accepts local drive and UNC image files', () => {
    expect(canViewInApp('a.png', 'C:\\d\\a.png')).toBe(true);
    expect(canViewInApp('A.JPG', 'D:/pics/A.JPG')).toBe(true);
    expect(canViewInApp('a.webp', '\\\\nas\\share\\a.webp')).toBe(true);
  });

  it('refuses non-images, URI-style paths, device paths and archive members', () => {
    expect(canViewInApp('a.txt', 'C:\\d\\a.txt')).toBe(false);
    expect(canViewInApp('a.png', 'ftp://host/a.png')).toBe(false);
    expect(canViewInApp('a.png', 'recent://a.png')).toBe(false);
    expect(canViewInApp('a.png', '\\\\?\\C:\\a.png')).toBe(false);
    expect(canViewInApp('a.png', 'C:\\d\\x.zip\\a.png')).toBe(false);
    expect(canViewInApp('a.png', 'a.png')).toBe(false);
  });
});
