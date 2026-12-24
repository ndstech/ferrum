# Update signing key (owner guide, FER-609)

Ferrum installs an update only when it is signed with your key. Until a public key is committed,
the update feature is hidden, makes no network request, and releases build as before.

**Never paste the private key or its password anywhere else**: not into chat, an AI assistant,
an issue, a PR, a commit, NTMS or a log. The only places are your own PC, your offline backup and
the two GitHub secrets below.

## 1. Create the key (once, on your own PC)

In a checkout of the repo, after `npm ci`, in your own terminal (not one an assistant can read):

```powershell
npx tauri signer generate -w "$env:USERPROFILE\.ferrum-signing\ferrum-updater.key"
```

Give it a strong password when asked (an empty password is not accepted by the release workflow).
This writes two files:

- `ferrum-updater.key` - private. Keep it outside the repo.
- `ferrum-updater.key.pub` - public. Safe to share.

## 2. Back it up

Copy the private key file to offline storage (for example an encrypted USB drive) and keep the
password in your password manager.

## 3. Add the two GitHub secrets

In the `ndstech/ferrum` repository: Settings > Secrets and variables > Actions > New repository
secret.

| Secret                               | Value                                     |
| ------------------------------------ | ----------------------------------------- |
| `TAURI_SIGNING_PRIVATE_KEY`          | the whole content of `ferrum-updater.key` |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | the password of that key                  |

## 4. Commit the public key

Put the content of `ferrum-updater.key.pub` (one line of base64) into `plugins.updater.pubkey` in
`src-tauri/tauri.conf.json`, leave the rest of that block as it is, and merge it through a PR.
Add the secrets first: with a public key and a missing secret the release workflow fails.

## 5. Release

Push the version tag as usual. The draft release then holds the installer, its `.sig` and
`latest.json`. Update notes come from `docs/release/v<version>/RELEASE-NOTES.md`.

Publish the draft as a **normal release, not a pre-release**, and mark it as the latest release.
The app looks at `releases/latest/download/latest.json`, and GitHub's "latest" skips drafts and
pre-releases. A latest release without `latest.json` (for example one built without the key) stops
update checks from finding anything until the next signed release.

The first version with the updater must be installed by hand once.

## Rotation

To replace the key, make a new pair, commit the **new** public key, and release that version while
the secrets still hold the **old** private key: installed copies accept it because it is signed
with the old key, and from then on they expect the new one. Then put the new private key and
password into the secrets before the following release.

## If the key is lost or leaked

- Lost: installed copies cannot be updated. Make a new pair, commit the public key, and users
  install that version by hand once.
- Leaked: remove the GitHub secrets at once, check the releases page for anything you did not
  publish, then rotate as above (or, if you cannot trust the old key at all, make a new pair and
  ask users to install by hand).
