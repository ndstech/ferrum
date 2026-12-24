#!/usr/bin/env node
/**
 * FER-609: writes `latest.json` for a release build.
 *
 *   node scripts/make-latest-json.mjs <installer.exe> <latest.json>
 *
 * Reads `<installer.exe>.sig` next to the installer, the version from src-tauri/tauri.conf.json and
 * the notes from docs/release/v<version>/RELEASE-NOTES.md (empty when there are none). In GitHub
 * Actions the pushed tag must be `v<version>`.
 */
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { latestJson } from './lib/latest-json.mjs';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');

const [installer, output] = process.argv.slice(2);
if (!installer || !output) {
  console.error('Usage: node scripts/make-latest-json.mjs <installer.exe> <latest.json>');
  process.exit(2);
}

const conf = JSON.parse(readFileSync(join(ROOT, 'src-tauri', 'tauri.conf.json'), 'utf8'));
const notesFile = join(ROOT, 'docs', 'release', `v${conf.version}`, 'RELEASE-NOTES.md');
const manifest = latestJson({
  version: conf.version,
  installerName: basename(installer),
  signature: readFileSync(`${installer}.sig`, 'utf8'),
  notes: existsSync(notesFile) ? readFileSync(notesFile, 'utf8') : '',
  tag: process.env.GITHUB_REF_TYPE === 'tag' ? process.env.GITHUB_REF_NAME : undefined,
});
writeFileSync(output, `${JSON.stringify(manifest, null, 2)}\n`);
console.log(`Wrote ${output} for version ${manifest.version}`);
