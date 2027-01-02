# Installing and using Vault

> **Requires** a Mac with Apple Silicon (M1 or newer) and macOS 13.4 Ventura or later.

## 1. Download and install

1. Download `Vault.dmg` from the [latest release](https://github.com/Nwachukwu1300/vault/releases/latest).
2. Open the `.dmg` and drag **Vault** into **Applications**.
3. Eject the Vault disk image in Finder.

## 2. Open it the first time

macOS blocks Vault the first time you open it (see [why](#why-macos-warns-you)). You let it through once, and after that it opens like any other app.

**macOS 15 Sequoia and later**

1. Double-click **Vault** in Applications. macOS says it *could not verify* that Vault is free of malware. Click **Done** (not Move to Trash).
2. Open **System Settings → Privacy & Security** and scroll down to **Security**. You'll see *"Vault" was blocked to protect your Mac*.
3. Click **Open Anyway** and confirm with your password or Touch ID.
4. In the dialog that appears, click **Open Anyway** again. Vault starts.

If **Open Anyway** isn't there, double-click Vault once more and go straight back to Privacy & Security: the button only shows for about an hour after macOS blocks the app.

**macOS 13 Ventura and 14 Sonoma**

1. In Applications, Control-click (or right-click) **Vault** and choose **Open**.
2. Click **Open** in the dialog. Vault starts.

The Sequoia steps above work on these versions too.

<details>
<summary>Prefer the terminal?</summary>

This removes the "downloaded from the internet" flag, so macOS opens Vault without asking. It does the same as the steps above:

```sh
xattr -dr com.apple.quarantine /Applications/Vault.app
```
</details>

### Why macOS warns you

macOS only trusts apps that are signed and notarized with a paid Apple Developer certificate. Vault isn't, so Gatekeeper can't vouch for who made it. The warning is about the missing signature, not about anything macOS found in the app. Everything Vault runs is in this repo, the release `.dmg` is built by GitHub Actions from a tagged commit ([`release.yml`](../.github/workflows/release.yml)), and you can build it yourself with the [Development](../CONTRIBUTING.md) steps.

## 3. First run: setting up Vault

1. **Choose folders to index.** Click **Add Folder** for each folder you want searchable (× removes one), then click **Get Started**.
2. **Download search models.** Click **Download**. This is a one-time download of about 690 MB. **Cancel** stops it, and **Resume download** picks up where it left off. After this Vault works with Wi-Fi off.
3. **Ready to index your files.** Vault counts your documents, images, audio and videos and shows the estimated time and the index size on disk. Click **Start Indexing**.
4. **Indexing.** Documents become searchable first, then photos, then audio and video. You can search straight away; until indexing finishes, results say *Still indexing, results may be incomplete*. Big jobs show a progress bar with a **Pause** button. Keep Vault open while it works. If your folders hold nothing Vault can read, it says **No supported files found**.

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="screenshots/estimate-dark.png">
  <img src="screenshots/estimate-light.png" alt="Vault's indexing estimate: file counts by type, estimated time and index size" width="640">
</picture>
</div>

## 4. Using Vault

- **Search** by describing what's inside a file: "team dinner", "invoice from the plumber", "where we talked about the kiln". Narrow it down with **All Files, Images, Videos, Audio** and **Documents** in the sidebar.
- **Keys:** **↑ / ↓** move through results, **Enter** opens the file, **⌘ Enter** reveals it in Finder, **Esc** clears the search. The preview panel also has **Open** and **Reveal in Finder** buttons.
- PDF results tell you the page that matched, and audio and video results the moment it was said.
- **Versions and copies** of one file are stacked into one result led by the newest. Click **3 versions** (or **Duplicate ×2**) to see the rest. If Vault got it wrong, select a file and choose **Not a version of the others**, or stack a lone file with another through **Group with…** in the preview panel.
- **Staying current:** while Vault is open it picks up new, changed and deleted files on its own. Changes made while it was closed are caught up the next time you open it.
- **Settings** (the gear at the top right):
  - **Pause indexing on battery** (on by default) waits until you plug in.
  - **Re-index files** clears the index and builds it again.
  - **Reset Vault** clears your settings and index. Your files are never touched. To change which folders Vault searches, use **Reset Vault** and pick them again.
