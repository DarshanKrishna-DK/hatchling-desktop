# Publishing a release

Everything is ready to build in GitHub Actions. These are the steps only the owner can do.

## One time

1. **Create the GitHub repository** `hatchling-desktop` under the `DarshanKrishna-DK` account.
   The updater looks for updates at
   `https://github.com/DarshanKrishna-DK/hatchling-desktop/releases/latest/download/latest.json`
   (set in `src-tauri/tauri.conf.json` under `plugins > updater > endpoints`). If you use another
   owner or name, change that URL before the first release, because it is built into every copy.
   - **Public repository:** downloads and updates work as they are.
   - **Private repository:** release files are not publicly downloadable. Either make the
     repository public, or copy each release's files and `latest.json` to a public place
     (for example `https://get-hatchling.com/desktop/latest.json`) and put that URL in `endpoints`.

2. **Push the code:**
   ```sh
   git remote add origin https://github.com/DarshanKrishna-DK/hatchling-desktop.git
   git push -u origin main
   ```

3. **Add two Actions secrets** (repository Settings > Secrets and variables > Actions > New repository secret):

   | Name | Value |
   | --- | --- |
   | `TAURI_SIGNING_PRIVATE_KEY` | the whole contents of `.secrets/updater.key` |
   | `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | the contents of `.secrets/updater.key.password` |

   With the GitHub CLI:
   ```sh
   gh secret set TAURI_SIGNING_PRIVATE_KEY < .secrets/updater.key
   gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD < .secrets/updater.key.password
   ```

4. **Back up the key.** Copy `.secrets/updater.key` and its password into your password manager.
   If they are lost, apps already installed can never update again. `.secrets/` is git-ignored;
   never commit it. The matching public key is already in `tauri.conf.json` and is safe to share.

## Every release

1. Set the same version in `src-tauri/tauri.conf.json`, `package.json` and `src-tauri/Cargo.toml`.
2. Commit, then tag and push the tag:
   ```sh
   git tag v0.1.0
   git push origin v0.1.0
   ```
3. The **release** workflow builds on GitHub's machines:
   - macOS: one universal `.dmg` (Apple silicon and Intel), ad-hoc signed, plus the updater archive.
   - Windows: `_x64-setup.exe` (NSIS) and `.msi`, unsigned, plus the updater signatures.
   - `latest.json` for the updater.
   It creates a **draft** release with all of these attached. The macOS job also checks that the
   app really carries an ad-hoc signature and both CPU architectures.
4. Open the draft on GitHub, read through it, and click **Publish release**. Installed apps see the
   update within about six hours (or right away with **Check for updates** in the tray menu).

## Nothing to pay for

No Apple Developer account, no Windows certificate and no store listing is needed for any of the
above. See `docs/distribution.md` for what users see and for paid options if you change your mind.
