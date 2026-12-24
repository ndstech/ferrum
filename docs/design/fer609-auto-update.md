# FER-609: signed auto-update

Status: model chosen by the owner on 2026-12-24 (option A, signed in-app update).

## Decision

`tauri-plugin-updater` with a minisign key and the existing per-machine NSIS installer.
An update without a valid signature from the project key is never run.

## Flow

1. Check: on demand from Settings, and once a day after start while "Check for updates" is on.
   The setting is an opt-out. The request is a plain GET of `latest.json`; no identifiers are sent.
2. Offer: a newer version shows a notice with the version and release notes. Nothing is downloaded
   or installed before the user clicks Update.
3. Install: download, verify the signature, then start the installer. Windows shows its UAC prompt
   because the install is per machine. Ferrum closes for the install.
4. Refuse to install while copy, move, delete, archive or sync jobs are running; say which.

Release notes are untrusted text: render as plain text or through `safeMarkdown`, never as HTML.
The frontend cannot pass a URL, version or key; the backend owns the endpoint and the public key.

## Endpoint

`https://github.com/ndstech/ferrum/releases/latest/download/latest.json`

- GitHub's `latest` skips drafts and pre-releases. Releases up to v0.2.9 are pre-releases, so an
  update is only offered once a release is published as a normal release.
- HTTPS only. The updater refuses the same or a lower version.

## Keys (owner only)

- The owner creates the key pair on their own PC and keeps an offline backup with its password.
- The private key and password live only in GitHub Actions secrets `TAURI_SIGNING_PRIVATE_KEY` and
  `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. They never enter the repo, logs, chat or NTMS.
- The public key is committed. With no public key configured, the feature stays hidden and off.
- Losing the private key: users must install the next version by hand once. To rotate, ship a
  release signed with the old key that contains the new public key.

## Build

- `createUpdaterArtifacts` goes in a separate config overlay used only by `release.yml`, so local
  and CI builds keep working without the key.
- `release.yml` uploads the installer, its `.sig` and `latest.json` to the draft release. It fails
  if the signing secrets are missing. Secrets are passed only to the build step.
- Publishing the draft stays a manual step.

## Verification

- Unit: version comparison, missing key hides the feature, busy jobs block the install.
- End to end with a throwaway test key and a local endpoint: valid update accepted; altered
  installer, wrong key, missing signature and lower version all refused.
- An upgrade from 0.2.x must keep settings and the FerrumIndexer service.
- Opus security review before merge.

## Limits

- Installs up to 0.2.12 have no updater, so they need one manual upgrade.
- The installer has no Authenticode signature yet (FER-571); SmartScreen behaviour is unchanged.
