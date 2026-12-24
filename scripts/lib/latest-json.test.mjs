import { describe, expect, it } from 'vitest';
import { latestJson, signedVersion } from './latest-json.mjs';

/** The text of a `.sig` file as the Tauri CLI writes it (the signature bytes are not real). */
const sig = (comment) =>
  Buffer.from(
    `untrusted comment: signature from tauri secret key\nAAAA\ntrusted comment: ${comment}\nBBBB\n`,
  ).toString('base64');

const good = {
  version: '1.2.3',
  installerName: 'Ferrum_1.2.3_x64-setup.exe',
  signature: `${sig('timestamp:1\tfile:Ferrum_1.2.3_x64-setup.exe\tversion:1.2.3')}\n`,
  notes: 'Fixes.',
  pubDate: '2026-12-24T00:00:00.000Z',
};

describe('latest.json', () => {
  it('points at the installer of this release in ndstech/ferrum', () => {
    const manifest = latestJson({ ...good, tag: 'v1.2.3' });
    const platform = {
      signature: good.signature.trim(),
      url: 'https://github.com/ndstech/ferrum/releases/download/v1.2.3/Ferrum_1.2.3_x64-setup.exe',
    };
    expect(manifest).toEqual({
      version: '1.2.3',
      notes: 'Fixes.',
      pub_date: '2026-12-24T00:00:00.000Z',
      platforms: { 'windows-x86_64-nsis': platform, 'windows-x86_64': platform },
    });
  });

  it('reads the version a signature is bound to', () => {
    expect(signedVersion(sig('timestamp:1\tfile:a.exe\tversion:4.5.6'))).toBe('4.5.6');
    expect(signedVersion(sig('timestamp:1\tfile:a.exe'))).toBeNull();
    expect(signedVersion('')).toBeNull();
  });

  it.each([
    ['another tag', { tag: 'v1.2.4' }, /Tag/],
    ['another build', { installerName: 'Ferrum_1.2.2_x64-setup.exe' }, /not the build/],
    ['a name GitHub renames', { installerName: 'Ferrum 1.2.3 setup.exe' }, /not safe/],
    ['no signature', { signature: '' }, /bound to version "none"/],
    ['an old signature', { signature: sig('file:a\tversion:1.2.2') }, /bound to version "1.2.2"/],
    ['a bad version', { version: 'next' }, /Invalid version/],
  ])('refuses %s', (_name, change, message) => {
    expect(() => latestJson({ ...good, ...change })).toThrow(message);
  });
});
