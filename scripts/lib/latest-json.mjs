/**
 * FER-609: the `latest.json` manifest the app's updater reads from the newest ndstech/ferrum
 * release. See docs/release/updater-keys.md.
 */
export const RELEASE_REPO = 'ndstech/ferrum';

/** GitHub renames assets with other characters, which would break the download URL. */
const SAFE_NAME = /^[A-Za-z0-9._+-]+\.exe$/;
const VERSION = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;

/**
 * The version a Tauri `.sig` file was signed for (from the signed comment), or null. The app
 * refuses a signature without it, or one that names another version than the manifest.
 */
export function signedVersion(signature) {
  const text = Buffer.from(signature, 'base64').toString('utf8');
  const comment = text.split(/\r?\n/).find((line) => line.startsWith('trusted comment: '));
  const field = comment
    ?.slice('trusted comment: '.length)
    .split('\t')
    .find((part) => part.startsWith('version:'));
  return field ? field.slice('version:'.length) : null;
}

export function latestJson({ version, installerName, signature, notes = '', tag, pubDate }) {
  if (!VERSION.test(version ?? '')) throw new Error(`Invalid version "${version}"`);
  if (!SAFE_NAME.test(installerName ?? '')) {
    throw new Error(`Installer file name "${installerName}" is not safe for a release asset`);
  }
  if (!installerName.includes(version)) {
    throw new Error(`Installer "${installerName}" is not the build of version ${version}`);
  }
  if (tag !== undefined && tag !== `v${version}`) {
    throw new Error(`Tag "${tag}" does not match version ${version} of tauri.conf.json`);
  }
  const trimmed = (signature ?? '').trim();
  const signed = signedVersion(trimmed);
  if (signed !== version) {
    throw new Error(
      `The signature is bound to version "${signed ?? 'none'}", expected "${version}"`,
    );
  }
  const platform = {
    signature: trimmed,
    url: `https://github.com/${RELEASE_REPO}/releases/download/v${version}/${installerName}`,
  };
  return {
    version,
    notes,
    pub_date: pubDate ?? new Date().toISOString(),
    // The updater looks for the `-nsis` key first and falls back to the plain one.
    platforms: { 'windows-x86_64-nsis': platform, 'windows-x86_64': platform },
  };
}
