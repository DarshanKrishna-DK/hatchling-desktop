# Shipping Hatchling Desktop without paid code signing

Research notes and the plan for giving Hatchling Desktop to people on macOS and Windows without an Apple Developer account, without a Windows code signing certificate and without the Mac App Store. Researched in December 2026. Sources are listed under each section.

## The short version

1. Host the installers on **GitHub Releases**. It is free, fast, gives stable download links and is what the Tauri updater reads from.
2. **macOS:** ship a universal `.dmg` that is **ad-hoc signed** (`codesign -s -`). Apple silicon refuses to run code with no signature at all, and an ad-hoc signature costs nothing. People will still see a Gatekeeper warning the first time. They open the app once, then go to **System Settings > Privacy & Security** and click **Open Anyway**. Right-click > Open no longer works for this on macOS 15 Sequoia and later.
3. **Windows:** ship the NSIS `.exe` installer (and an `.msi` for people who prefer it). Windows SmartScreen will show "Windows protected your PC" until enough people have downloaded that exact file. People click **More info**, then **Run anyway**.
4. **Updates:** the Tauri updater checks a `latest.json` file on GitHub Releases and verifies every update with our own minisign key. That key is separate from Apple and Microsoft signing, it is free, and it keeps working without paid certificates.
5. **Package managers:** do not rely on the official Homebrew cask repository (it now disables casks that fail Gatekeeper). A Homebrew tap of our own is possible later. On Windows, winget, Scoop (extras bucket) and Chocolatey all accept unsigned installers, with their own checks.
6. **When it is worth paying:** if the warnings cost us too many installs, the cheapest real fix on Windows is Microsoft Artifact Signing (formerly Trusted Signing) from US $9.99 a month, but individual sign-up is limited to the United States and Canada. SignPath Foundation signs for free, but only for open source projects with an OSI license and no proprietary parts. On macOS the only way to remove the warning is the Apple Developer Program (US $99 a year) with notarization.

The rest of this page explains each point and gives the exact steps users will see.

---

## macOS

### What Gatekeeper does with an app that is not notarized

When a file is downloaded in a browser, macOS marks it with a "quarantine" flag. The first time a quarantined app opens, Gatekeeper checks that it is signed with an Apple Developer ID and notarized by Apple. Hatchling Desktop is neither, so macOS blocks the first launch and shows a message that it could not verify the app is free of malware.

- **macOS 15 Sequoia changed the way around this.** Before Sequoia, you could Control-click (right-click) the app and choose Open. Since Sequoia, that shortcut no longer overrides Gatekeeper. The only built-in way is: try to open the app, then go to **System Settings > Privacy & Security**, scroll to **Security**, and click **Open Anyway**. macOS asks for your login password and opens the app. Apple says the button is there for about an hour after the blocked launch.
- This still works on macOS 26 Tahoe for ad-hoc signed apps. Howard Oakley's tests on 26.6.1 (August 2026) found that a quarantined app with **no signature at all** is blocked in every case, while a quarantined **ad-hoc signed** app can be opened once the user approves it.
- After the first approved launch, the app opens normally from then on.

Sources:
- Apple, "Open a Mac app from an unknown developer": https://support.apple.com/guide/mac-help/open-a-mac-app-from-an-unknown-developer-mh40616/mac
- Michael Tsai, "Sequoia Removes Gatekeeper Contextual Menu Override" (July 2024): https://mjtsai.com/blog/2024/07/05/sequoia-removes-gatekeeper-contextual-menu-override
- iDownloadBlog on the Sequoia change (August 2024): https://www.idownloadblog.com/2024/08/07/apple-macos-sequoia-gatekeeper-change-install-unsigned-apps-mac/
- The Eclectic Light Company, "Living with(out) notarization" (October 2024): https://eclecticlight.co/2024/10/01/living-without-notarization/
- The Eclectic Light Company, "How can you run code that has not been notarised?" (August 2026, tested on macOS 26.6.1): https://eclecticlight.co/2026/08/11/how-can-you-run-code-that-hasnt-been-notarised/
- AppleInsider, runtime protection changes in Sequoia: https://appleinsider.com/inside/macos-sequoia/tips/whats-changed-in-runtime-protection-for-macos-sequoia

### Why we ad-hoc sign (and why Apple silicon needs it)

On Apple silicon Macs, every piece of executable code must carry a signature, or the system kills it at launch. A real Developer ID signature costs money, but an **ad-hoc** signature (`codesign -s -`, an identity of a single dash) is free and satisfies that rule. Without it, people on M1 and later Macs see "Hatchling Desktop is damaged and cannot be opened", which sounds far scarier than the normal Gatekeeper prompt and has no Open Anyway button.

Tauri supports this directly: setting `bundle > macOS > signingIdentity` to `"-"` in `tauri.conf.json` ad-hoc signs the app bundle during the build. Tauri's own docs note that ad-hoc signing does not stop macOS from asking the user to allow the app in Privacy & Security. That is expected.

What ad-hoc signing does **not** do: it does not identify us, it does not notarize, and it does not remove the Gatekeeper prompt. Only the Apple Developer Program (US $99 a year) plus notarization does that.

Sources:
- Tauri, "macOS Code Signing", section "Ad-Hoc Signing": https://v2.tauri.app/distribute/sign/macos/
- Apple Developer Forums, "Resolving Trusted Execution Problems" (Apple DTS): https://developer.apple.com/forums/thread/706442
- Apple Developer Forums, "App is damaged and cannot be opened, despite being codesigned": https://developer.apple.com/forums/thread/740728
- electron-builder issue on unsigned arm64 builds being reported as damaged: https://github.com/electron-userland/electron-builder/issues/5850
- Rust users forum, Apple silicon bundles that seem broken until ad-hoc signed: https://users.rust-lang.org/t/how-to-create-macos-bundles-for-apple-silicon-they-always-seem-broken/132678

### The Terminal alternative: removing the quarantine flag

People who are comfortable with Terminal can skip the Open Anyway steps by removing the quarantine flag after copying the app to Applications:

```sh
xattr -dr com.apple.quarantine "/Applications/Hatchling Desktop.app"
```

This tells macOS the file was not downloaded, so Gatekeeper does not check it on launch. It only works because the app is ad-hoc signed (an app with no signature still fails on Apple silicon). We offer it as a second option, not the main one: it skips a safety check, and Howard Oakley's advice is that people should not strip quarantine from code they have not checked. The Open Anyway button is the path Apple supports.

Sources:
- QtPass, an open source app that now documents exactly this pair of options (Open Anyway or `xattr`): https://qtpass.org/macos
- The Eclectic Light Company (comment from the author on removing the quarantine flag): https://eclecticlight.co/2026/08/11/how-can-you-run-code-that-hasnt-been-notarised/

### Homebrew: the official cask repository is closed to unsigned apps

- Homebrew 5.0.0 (12 November 2025) deprecated casks without code signing, deprecated the `--no-quarantine` flag, and said: "We will disable all Homebrew/homebrew-cask casks that fail Gatekeeper checks in September 2026."
- Homebrew 6.0.0 (11 June 2026) repeated that this was still on track.
- It happened on **1 September 2026**. For example, the QtPass cask now reads `disable! date: "2026-09-01", because: :fails_gatekeeper_check`. Third-party counts put the number of disabled casks at about 600.
- Homebrew maintainers have said they do not check signing status on **third-party taps**, so a tap of our own (`brew tap hatchling/tap`) could still list Hatchling Desktop. Users would still meet Gatekeeper on first launch, and the maintainers have said they may add a warning-level audit for taps that strip quarantine in a post-install step. We should not strip quarantine from a cask.

Recommendation: no Homebrew cask at launch. If people ask for one, add our own tap that installs the same `.dmg`, and keep the Open Anyway instructions.

Sources:
- Homebrew 5.0.0 release notes: https://brew.sh/2025/11/12/homebrew-5.0.0/
- Homebrew 6.0.0 release notes: https://brew.sh/2026/06/11/homebrew-6.0.0/
- Homebrew issue #20755, removing `--no-quarantine` and the 1 September 2026 date: https://github.com/Homebrew/brew/issues/20755
- Homebrew discussion #6482, why unsigned casks are deprecated and the position on third-party taps: https://github.com/orgs/Homebrew/discussions/6482
- Workbrew, "What Homebrew 5.0.0 means for your Mac fleet": https://workbrew.com/blog/what-homebrew-5-0-0-means-for-your-mac-fleet
- 1dot.ai, "Cask has been disabled in Homebrew? What it means" (2026, third-party counts): https://1dot.ai/blog/homebrew-cask-has-been-disabled-fix

### Turning on notarization

The release workflow (`.github/workflows/release.yml`) already knows how to sign with a Developer ID and notarize. It switches on by itself as soon as the `APPLE_CERTIFICATE` secret exists; until then it keeps building ad-hoc signed apps exactly as before. This is what VS Code, Discord, Raycast and every other Mac app outside the App Store do, and it is the only thing that removes the "Apple could not verify ... is free of malware" message.

1. **Join the Apple Developer Program** (US $99 a year) at https://developer.apple.com/programs/enroll/ with an Apple Account that has two-factor authentication. An individual account is fine; an organization needs a D-U-N-S number. Approval can take a day or two.
2. **Create a Developer ID Application certificate.** On a Mac, open Keychain Access > Certificate Assistant > Request a Certificate From a Certificate Authority, save the request to disk. Then at https://developer.apple.com/account/resources/certificates/add choose **Developer ID Application** (not "Apple Development" or "Mac App Distribution"), upload the request, download the certificate and double-click it to add it to your login keychain. Only the Account Holder can create Developer ID certificates.
3. **Export it as a .p12.** In Keychain Access > My Certificates, right-click "Developer ID Application: <your name> (<team id>)", choose Export, save as `certificate.p12` and set a password.
4. **Turn it into base64:** `base64 -i certificate.p12 | pbcopy`. The clipboard now holds the value for `APPLE_CERTIFICATE`.
5. **Create notarization credentials.** Preferred: an App Store Connect API key. At https://appstoreconnect.apple.com/access/integrations/api create a Team key with the **Developer** role, note the Key ID and the Issuer ID, and download `AuthKey_<key id>.p8` (it can be downloaded only once). Alternative: an app-specific password for your Apple Account from https://account.apple.com (Sign-In and Security > App-Specific Passwords), plus your Team ID from https://developer.apple.com/account (Membership details).
6. **Add the GitHub secrets** in the repository under Settings > Secrets and variables > Actions:

   | Secret | Value |
   | --- | --- |
   | `APPLE_CERTIFICATE` | the base64 text from step 4 |
   | `APPLE_CERTIFICATE_PASSWORD` | the .p12 password from step 3 |
   | `APPLE_API_KEY` | the API Key ID (API key route) |
   | `APPLE_API_ISSUER` | the Issuer ID (API key route) |
   | `APPLE_API_KEY_P8` | the whole text of the `.p8` file, including the BEGIN and END lines (API key route) |
   | `APPLE_ID` | your Apple Account email (Apple ID route, only if not using the API key) |
   | `APPLE_PASSWORD` | the app-specific password (Apple ID route) |
   | `APPLE_TEAM_ID` | the 10-character Team ID (Apple ID route) |

   `APPLE_SIGNING_IDENTITY` is not a secret: the workflow reads it from the imported certificate. If both notarization routes are set, the API key is used.
7. **Release as usual.** Push a version tag. The macOS job signs the app with the hardened runtime and `src-tauri/Entitlements.plist`, sends it to Apple, staples the ticket to the `.app`, then notarizes and staples the `.dmg` as well. The "Check the macOS signature" step fails the build unless `codesign --verify --deep --strict`, `spctl -a -t exec` and `xcrun stapler validate` (app and dmg) all pass and the signature is not ad-hoc.

Things to know:
- **Entitlements.** The hardened runtime blocks some things unless the app asks for them. Hatchling Desktop asks for one: `com.apple.security.automation.apple-events`, because Feed me asks Finder for the selected files through AppleScript. It does not need JIT (WebKit runs JavaScript in its own process), the microphone or camera, or network entitlements (those are for sandboxed apps). Watch with me's system audio uses ScreenCaptureKit, which needs the user's Screen Recording permission but no entitlement.
- **Keychain prompt after the switch.** The sign-in session is kept in the macOS Keychain. Moving from an ad-hoc to a Developer ID signature changes the app's identity, so macOS may ask once whether Hatchling Desktop may use its saved item, or the user may need to sign in again.
- **Updates keep working.** The updater's minisign key is separate from Apple signing.
- **Homebrew.** Homebrew 5.0.0 announced that casks failing Gatekeeper checks would be disabled in the official cask repository from September 2026 (see the Homebrew section above). A notarized build passes Gatekeeper, so it can be listed in `homebrew/cask`.
- If the certificate is set but no notarization credentials are, the build fails on purpose: a signed but not notarized app still shows the warning.

Sources:
- Tauri, "macOS Code Signing" (environment variables, notarization, CI): https://v2.tauri.app/distribute/sign/macos/
- Apple, "Notarizing macOS software before distribution": https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution
- Apple, "Developer ID": https://developer.apple.com/developer-id/
- Homebrew 5.0.0 release notes: https://brew.sh/2025/11/12/homebrew-5.0.0/

---

## Windows

### What SmartScreen shows for an unsigned installer

Microsoft Defender SmartScreen checks two things when someone runs a downloaded file: whether it is signed by a known publisher, and whether that exact file (its hash) has a history of clean downloads. An unsigned installer has neither at first, so Windows shows a blue box: **"Windows protected your PC"**. People click **More info**, check the app name, and click **Run anyway**.

How reputation builds, from Microsoft's own page (updated August 2026):
- "There is no exact threshold, but it can take several weeks and hundreds of clean installs from a wide audience."
- "Unsigned files must build reputation anew with every update." Every new version starts again from zero, because the reputation belongs to the file hash.
- There is no way to submit a file for review for consumer PCs. Reputation only grows from real downloads.
- EV certificates no longer skip SmartScreen. Even a signed app shows a warning until its certificate builds reputation.
- On Windows 11, **Smart App Control** (when it is on) can block unsigned files that have no positive reputation, with no Run anyway button. Smart App Control is only on for some PCs (it starts in an evaluation mode on new Windows 11 installs), but where it is on, people will not be able to install an unsigned build. Company PCs can also block the Run anyway button by policy.

Sources:
- Microsoft Learn, "SmartScreen reputation for Windows app developers": https://learn.microsoft.com/windows/apps/package-and-deploy/smartscreen-reputation
- Eric Lawrence (former Microsoft), "Best Practices for SmartScreen AppRep" (November 2024): https://textslashplain.com/2024/11/15/best-practices-for-smartscreen-apprep/
- Eric Lawrence, "SmartScreen Application Reputation, with Pictures": https://textslashplain.com/2023/08/23/smartscreen-application-reputation-in-pictures
- Microsoft Q&A on Trusted Signing and SmartScreen reputation: https://learn.microsoft.com/en-us/answers/questions/5855708/trusted-signing-regression-in-smartscreen-reputati

### winget, Scoop and Chocolatey

All three accept unsigned installers. None of them makes SmartScreen go away for people who download from the website, but installing through a package manager usually does not show the SmartScreen prompt, because the file is not opened from a browser download.

- **winget** (`microsoft/winget-pkgs`): submissions are a pull request with a manifest. Microsoft's pipeline downloads the installer, scans it with several antivirus engines, installs and uninstalls it silently, and a moderator reviews it. The rules require that the installer URL comes straight from the publisher's release location (a GitHub Releases URL counts), that it supports silent install, and that it is not flagged as malware. Signing is not listed as a requirement. Our NSIS installer supports `/S` for silent installs.
- **Scoop**: the `main` bucket is only for command line tools, so a GUI app like ours belongs in the `extras` bucket (or a bucket of our own). Manifests point at the release download and a hash. No signing rule.
- **Chocolatey** community repository: every package version goes through an automated validator, a verifier that installs and uninstalls it, a virus scan and a human moderator. The moderation page has no signing requirement.

Recommendation: after the first public release is stable, submit to winget first (largest reach, built into Windows 11), then Scoop extras. Chocolatey is optional.

Sources:
- Microsoft Learn, "Submit your manifest to the repository" (winget, updated July 2026): https://learn.microsoft.com/en-us/windows/package-manager/package/repository
- Scoop, criteria for the main bucket: https://github.com/ScoopInstaller/Scoop/wiki/Criteria-for-including-apps-in-the-main-bucket
- Scoop extras bucket: https://github.com/ScoopInstaller/Extras
- Chocolatey community repository moderation: https://docs.chocolatey.org/en-us/community-repository/moderation/

---

## Hosting and updates

### GitHub Releases

GitHub Releases is free for public and private repositories, serves files from a CDN, and gives each release stable URLs such as `https://github.com/<owner>/hatchling-desktop/releases/latest/download/latest.json`. The official Tauri GitHub Action (`tauri-apps/tauri-action`) builds the app on GitHub's macOS and Windows machines, creates a draft release, uploads the installers and writes the updater's `latest.json`. Our workflow is in `.github/workflows/release.yml`.

One limit: a **private** repository's release files are not publicly downloadable. If the repository stays private, the downloads and `latest.json` must be copied to a public place (for example get-hatchling.com) and the updater endpoint changed to point there.

Source:
- tauri-action README: https://github.com/tauri-apps/tauri-action

### The Tauri updater does not need Apple or Microsoft signing

The Tauri updater plugin verifies every update with a **minisign** key pair that we generate ourselves (`tauri signer generate`). The private key signs each update during the build (via the `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` environment variables), and the public key is built into the app (`plugins > updater > pubkey` in `tauri.conf.json`). The app refuses any update whose signature does not match. Tauri's docs say this check "cannot be disabled". It is completely separate from OS code signing, costs nothing, and works with unsigned builds.

Things to know:
- If the private key is lost, existing installs can never be updated again. Back it up somewhere safe outside the repository.
- On Windows, an update downloads and runs the new NSIS installer in passive mode. SmartScreen does not prompt for this, because the file is not a browser download, but the new file still starts with no reputation for people who download it from the website.
- On macOS, the updater replaces the app bundle in place. The quarantine flag is not added to files the app downloads itself, so people do not need to click Open Anyway again after an update. (This matches how other unsigned Tauri apps behave, but we have not yet confirmed it on a Mac ourselves.)

Sources:
- Tauri, "Updater" plugin: https://v2.tauri.app/plugin/updater/
- Tauri, "macOS Code Signing": https://v2.tauri.app/distribute/sign/macos/

---

## If we decide to pay later

| Option | Cost | Removes the warning? | Who can use it |
| --- | --- | --- | --- |
| Apple Developer Program + notarization | US $99 a year | Yes on macOS, at once | Anyone |
| Microsoft Artifact Signing (formerly Trusted Signing) | From US $9.99 a month (Basic, 5,000 signatures a month) | Not at once. Reputation is tied to the certificate, so it carries over between versions and grows faster | Organizations in many countries. **Individuals only in the US and Canada.** Needs a paid Azure subscription and identity checks that can take 1 to 30 business days |
| SignPath Foundation | Free | Same as above (a real certificate, issued to SignPath Foundation) | **Open source projects only**: OSI-approved license with no commercial dual licensing, no proprietary components, already released, actively maintained, built from source in an automated, verifiable way. If the Hatchling Desktop repository stays private or bundles anything proprietary, it does not qualify |
| Traditional OV certificate from a certificate authority | A few hundred US dollars a year (typical, varies by vendor), plus a hardware token or cloud key storage | Same as Artifact Signing | Anyone who passes the CA's checks |
| Microsoft Store | Check the current Partner Center terms (the individual developer fee has changed over time) | Yes on Windows | Anyone |

Notes:
- Hatchling Desktop bundles the `get-hatchling` package (MIT licensed), so an open source release under MIT is possible. Whether the Hatchling brand assets in it count as proprietary for SignPath is a question to ask SignPath before applying.
- EV certificates are no longer worth extra money for SmartScreen. Microsoft says they no longer give instant reputation.

Sources:
- Microsoft Learn, SmartScreen page (Artifact Signing price and EV note): https://learn.microsoft.com/windows/apps/package-and-deploy/smartscreen-reputation
- Azure Artifact Signing pricing: https://azure.microsoft.com/en-us/pricing/details/artifact-signing/
- Microsoft Learn, "Quickstart: Set up Artifact Signing" (regions, individual validation, no free or trial subscriptions): https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart
- Microsoft Q&A, individual Artifact Signing outside the US and Canada: https://learn.microsoft.com/en-nz/answers/questions/6043955/individual-artifact-signing-in-united-kingdom
- SignPath Foundation: https://signpath.org/
- SignPath Foundation terms and conditions for free open source signing: https://signpath.org/terms

---

## Recommendation

Ship unsigned (ad-hoc signed on macOS) from GitHub Releases, with honest install steps right next to the download buttons, and the Tauri updater so people only go through the warning once. Revisit paid signing if install numbers show many people giving up at the warning. If we do pay, the order is: Apple Developer Program first (it removes the macOS warning completely and at once), then Artifact Signing on Windows if we are eligible, or SignPath Foundation if the project becomes open source.

---

## Install instructions for users

These are the words to put on the download page and in the README. They are written for people who have never seen these warnings before.

### macOS (macOS 11 Big Sur or later, Intel and Apple silicon)

1. Download the file that ends in **`_universal.dmg`** (for example `Hatchling Desktop_0.1.0_universal.dmg`) from the releases page.
2. Open the file and drag **Hatchling Desktop** into the **Applications** folder.
3. Open **Hatchling Desktop** from Applications. macOS says it cannot check the app for malware and will not open it. Click **Done** (or **OK**). Do not click Move to Trash.
4. Open **System Settings**, then **Privacy & Security**. Scroll down to **Security**. You will see a line saying "Hatchling Desktop" was blocked. Click **Open Anyway**.
5. Enter your Mac login password and click **OK**, then click **Open Anyway** once more if asked.
6. Hatchling Desktop starts, and your mascot appears in the bottom right corner. You only need to do this once.

Why the warning appears: Apple shows it for every app whose maker has not paid for an Apple Developer account and sent the app to Apple for checking. Hatchling Desktop is signed in the free way Apple allows (an "ad-hoc" signature), so Apple silicon Macs can run it, but Apple does not know who made it. The warning is not a sign that something is wrong with the file.

If you prefer Terminal, steps 3 to 5 can be replaced with:

```sh
xattr -dr com.apple.quarantine "/Applications/Hatchling Desktop.app"
```

### Windows (Windows 10 and 11)

1. Download the file that ends in **`_x64-setup.exe`** (for example `Hatchling Desktop_0.1.0_x64-setup.exe`) from the releases page.
2. Open it. If Windows shows a blue box saying **"Windows protected your PC"**, click **More info**.
3. Check that the app name says Hatchling Desktop, then click **Run anyway**.
4. The installer runs without asking for an administrator password (it installs just for you). When it finishes, your mascot appears in the bottom right corner, and the Hatchling icon is in the taskbar notification area.

Why the warning appears: Windows shows it for new programs that are not signed with a paid certificate and that few people have downloaded yet. As more people install Hatchling Desktop, the warning appears less often, but it can come back for a while after each new version.

If your PC has **Smart App Control** turned on, or your company manages it, Windows may block the installer with no Run anyway button. In that case, Hatchling Desktop cannot be installed on that PC until we sign it.

### Uninstalling

- **macOS:** quit Hatchling Desktop from the menu bar icon, then drag it from Applications to the Bin. If you turned on Start at login, turn it off in the menu first (or remove the Hatchling Desktop item from `~/Library/LaunchAgents`).
- **Windows:** Settings > Apps > Installed apps > Hatchling Desktop > Uninstall.
