# appimage-menu

Manage AppImages in your Linux application menu from the command line. Drop a type 2 AppImage into a folder to add its launcher and icon. Remove the file to remove its menu entry. Customize names, icons and launch arguments with the CLI, a menu editor or a TOML file.

## Desktop compatibility

`appimage-menu` targets Linux desktop environments and application launchers that read standard [freedesktop.org desktop entries](https://specifications.freedesktop.org/desktop-entry/latest/). It writes `.desktop` files to `~/.local/share/applications` by default.

- **Tested on** KDE Plasma with KMenuEdit.
- **Manual sync** runs on demand with `appimage-menu sync`.
- **Automatic sync** requires a systemd user session. Run `appimage-menu watch enable` to sync at login and when the folder changes.

## Install

Install GNU coreutils, desktop-file-utils and squashfs-tools on the host. On Fedora use `sudo dnf install desktop-file-utils squashfs-tools`. On Ubuntu use `sudo apt install desktop-file-utils squashfs-tools`.

### Linux binaries

Download the archive for your CPU (`uname -m`) and `SHA256SUMS` from [GitHub Releases](https://github.com/wmdanor/appimage-menu/releases/latest). Choose `x86_64` for Intel/AMD or `aarch64` for ARM64. Run these commands from the download directory.

```sh
archive="appimage-menu-$(uname -m)-unknown-linux-musl.tar.gz"
grep -F "  $archive" SHA256SUMS | sha256sum --check - &&
  tar -xzf "$archive" appimage-menu &&
  install -Dm755 appimage-menu "$HOME/.local/bin/appimage-menu"
```

### Cargo

Use a recent stable Rust toolchain. To install or update to a specific release, set the desired tag.

```sh
cargo install --locked --git https://github.com/wmdanor/appimage-menu.git --tag v0.3.0 appimage-menu
```

For a local checkout use `cargo install --locked --path .`. Cargo normally installs to `~/.cargo/bin`. Ensure your chosen installation directory is on PATH. Run `appimage-menu --version` to verify it. After changing the binary location, run `appimage-menu watch enable` again if you use automatic sync.

### Update the CLI

Run `appimage-menu update --check` to compare your version with the latest stable GitHub release. Run `appimage-menu update` to install a newer release via Cargo using its exact tag and the same installation root. Both commands require curl. For standalone binaries, use `--check` and follow the Linux binary instructions above.

Updates run only on request. They leave your AppImages, configuration and systemd units untouched. Versions before 0.2.0 need the install command above once.

### First run

For a new installation, run these commands.

```sh
appimage-menu init
appimage-menu list
appimage-menu watch enable
appimage-menu watch status
```

On first setup, `init` or `watch enable` prompts for a folder in a terminal. Press Enter for `~/Applications`. If `~/Programs/AppImages` already exists, the prompt suggests that legacy directory instead. Without a terminal the suggested folder is used automatically. To choose a folder explicitly, run `appimage-menu init --directory "$HOME/AppImages"` on first setup. The folder is created if missing. A saved path always takes precedence.

Installing the CLI alone leaves your menu untouched. A fresh configuration starts with no app overrides. Automatic synchronization is off until you run `watch enable`.

The CLI reads bundled metadata with `unsquashfs` and gives the owner permission to run valid images. Only regular files directly in the selected folder with a case-insensitive `.AppImage` extension are scanned. Use `appimage-menu directory "$HOME/Other Folder"` to select an existing folder. This updates the menu and the active watcher. Move your files separately.

### Switching from the Python script

The two programs manage the same desktop IDs. Stop the previous user units before the first sync. Back up the Python script and units before installing. Ensure the command resolves to the Rust binary.

```sh
systemctl --user disable --now appimage-menu.path appimage-menu.service
appimage-menu init
appimage-menu watch enable
```

On first use, the CLI imports `~/.local/state/appimage-menu/presentation.json` and reads the current generated launchers. It leaves the legacy JSON in place. To switch back, run `appimage-menu watch disable` then restore the Python script and units before running `systemctl --user enable --now appimage-menu.path appimage-menu.service`.

## Command reference

Run `appimage-menu --help` for the command list, `appimage-menu --version` for the installed version, and `appimage-menu help set` or `appimage-menu set --help` for full command help. The short form `-h` prints a summary. Nested commands have their own help, for example `appimage-menu watch enable --help`.

### Initialize and inspect

| Command | Effect |
| --- | --- |
| `appimage-menu init` | Create the configured folder and TOML if needed, import existing preferences on first use and sync once. Safe to repeat. |
| `appimage-menu sync` | Save edits to managed desktop entries, refresh managed launchers and icons, and remove entries for missing files. Preferences survive removal. Retry once copying finishes if a file was incomplete. |
| `appimage-menu list` | Print tab-separated desktop IDs, names and launch commands. Run sync first if the folder has pending changes. |
| `appimage-menu config` | Print the effective TOML to stdout and its path to stderr. Before initialization this shows defaults and any legacy settings. |
| `appimage-menu directory "$HOME/AppImages"` | Save the absolute path of an existing folder, sync it and update the active watcher. Move files separately. Entries for files missing from the new folder are removed. |

### Manage AppImages

Run `appimage-menu init` first. The following commands use regular type 2 AppImages with a valid desktop file in the image root. File inspection does not execute the application.

| Command | Effect |
| --- | --- |
| `appimage-menu inspect ~/Downloads/Editor.AppImage` | Show the bundled name, desktop ID, version if provided, embedded update information, effective source and matching files. |
| `appimage-menu install ~/Downloads/Editor.AppImage` | Move a new file into the selected folder. If an installed copy matches, offer to replace it. |
| `appimage-menu replace ~/Downloads/Editor.AppImage` | Require one matching installation. Confirm before replacing, or use `--yes` for the same ID. |
| `appimage-menu duplicates` | List desktop IDs found more than once and their file paths. |
| `appimage-menu uninstall editor.desktop` | Delete the image and remove its launcher after confirmation. Keep preferences and update sources. Supply the full installed file path to select a duplicate. Use `--yes` to skip confirmation. |

Matching uses the internal desktop ID even when the downloaded filename changes. When the ID changes, a unique exact match on the original bundled Name can be confirmed manually. The prompt identifies both IDs. Confirmation copies overrides, transfers the GitHub source and updates applicable MIME defaults. A conflicting launcher or configuration blocks migration. Neither a name nor an ID proves who published the file. Check the source before accepting a replacement.

The incoming file is staged in the managed folder. The old image is kept for rollback during synchronization. The source is removed only after successful registration. Plain folder synchronization still allows side-by-side versions. Use the import commands for replacement.

### Optional double-click integration

Install KDialog, shared-mime-info and desktop-file-utils. The current dialog uses KDE's KDialog in all desktop environments. Preview it with `appimage-menu open ~/Downloads/Editor.AppImage` and choose Cancel to keep everything unchanged.

- `appimage-menu handler enable` registers a user-level MIME type and hidden launcher for AppImage files. Reopen Dolphin to refresh its associations.
- `appimage-menu handler disable` removes these two files and refreshes the MIME caches. Run this before uninstalling the CLI. Run enable again if you move the CLI.

This provides a separate KDE dialog for AppImages. **Launch** starts the selected file once, granting owner execute permission if necessary. **Register** moves a new app into the configured folder. **Replace** appears instead when one installed application matches. Neither registration nor replacement launches the app. A file already in the managed directory only needs Launch or Cancel. Ambiguous matches stop the operation.

### Update installed AppImages

Run these commands only for applications you trust. Checks contact the configured or embedded source. Neither menu synchronization nor double-click registration checks for updates.

```sh
appimage-menu inspect ~/Downloads/Editor.AppImage
appimage-menu upgrade --check
appimage-menu upgrade editor.desktop --check
appimage-menu upgrade editor.desktop
```

Without an ID, `upgrade` checks every installed application and prompts before each replacement. Use `--yes` to accept same-ID updates including possible downgrades. The separate `update` command updates the CLI.

The CLI selects a source for each app in this order.

1. A manual GitHub override for its desktop ID, if configured. A failed override does not trigger an automatic fallback.
2. The Type 2 AppImage's ELF `.upd_info` section. Both `zsync` and `gh-releases-zsync` are supported, including named tags like `continuous`.
3. If neither exists, the app is skipped. A malformed or unsupported entry is reported without running the updater for it.

Inspection reads the metadata locally without launching the app. For embedded checks and delta downloads, put [AppImageUpdate's appimageupdatetool](https://github.com/AppImageCommunity/AppImageUpdate/releases) on PATH under the name `appimageupdatetool`. Verify the helper with `appimageupdatetool --version`. If using its AppImage build without FUSE, set `APPIMAGE_EXTRACT_AND_RUN=1`. Manual GitHub overrides work independently with curl.

The helper checks for changes and updates a private copy using zsync. This saves network traffic but still needs temporary disk space. The CLI preserves the installed filename for this transport, checks the result's desktop ID and CPU architecture and applies the usual replacement and rollback logic. An ID change needs explicit confirmation. A zsync checksum does not authenticate the publisher.

#### Publishing your own AppImage

Use [appimagetool](https://docs.appimage.org/packaging-guide/optional/updates.html) with an update string when creating the AppImage. For GitHub Releases, replace the owner, repository and asset pattern with your own. Use a separate pattern for each architecture.

```sh
appimagetool -u 'gh-releases-zsync|owner|editor|latest|Editor-*-x86_64.AppImage.zsync' \
  Editor.AppDir Editor-1.0.0-x86_64.AppImage
appimage-menu inspect Editor-1.0.0-x86_64.AppImage
```

Publish the resulting AppImage and its matching `.zsync` sidecar together in each release. Keep the internal desktop ID stable. For self-hosted updates use a stable URL such as `zsync|https://example.org/Editor-x86_64.AppImage.zsync` on a server supporting HTTP range requests. Include the metadata in every build. Existing images with an empty section need a manual upgrade or override to get started.

### Manual GitHub Releases override

Use curl and choose a trusted public repository for each desktop ID. The following example uses Obsidian. Substitute the ID printed by `appimage-menu list` on your computer.

```sh
appimage-menu github obsidian.desktop obsidianmd/obsidian-releases 'Obsidian-*.AppImage'
appimage-menu upgrade --check
appimage-menu upgrade obsidian.desktop
```

The equivalent configuration is

```toml
[github."obsidian.desktop"]
repository = "obsidianmd/obsidian-releases"
asset = "Obsidian-*.AppImage"
```

Run `appimage-menu github ID` without a repository to remove the override and restore automatic detection. A fresh configuration has no overrides.

The asset glob must select one AppImage from the latest stable release after filtering common CPU labels. A GitHub SHA-256 digest is required. The check compares local bytes with that digest. A different build may be older than yours. Review the release before accepting or use `--yes` only if you accept that risk. A changed desktop ID still requires explicit confirmation. Downloads are verified for size, SHA-256, CPU and app identity before installation.

### Automatic menu synchronization

The `watch` group manages user systemd units. The path unit monitors the selected AppImage directory. Save manual TOML or menu edits with a separate `appimage-menu sync`.

| Command | Effect |
| --- | --- |
| `appimage-menu watch enable` | Synchronize now, install user units and start watching. Also enable a sync at login. Disable the Python units before switching. |
| `appimage-menu watch status` | Inspect watcher and worker states. The watcher normally shows active/waiting. The worker exits after each sync and normally shows inactive/dead and Result=success. |
| `appimage-menu watch disable` | Stop watching and disable login sync. Keep unit files, preferences and launchers for manual sync or reactivation. |

### Customize a launcher

Use `appimage-menu set <ID> <FIELD> <VALUE>` to replace a single setting and synchronize immediately. Replace `example.desktop` with an ID from the first column of `list`. Settings follow the bundled desktop filename across releases. Versions with the same ID share preferences. For an ID change, use the confirmed replacement flow above to transfer preferences.

| Field | Example | TOML setting and behavior |
| --- | --- | --- |
| name | `appimage-menu set example.desktop name 'My notes'` | `Name` sets the menu label. |
| description | `appimage-menu set example.desktop description 'Note editor'` | `GenericName` provides a short description. |
| comment | `appimage-menu set example.desktop comment 'Research notes'` | `Comment` provides a longer description or tooltip. |
| icon | `appimage-menu set example.desktop icon accessories-text-editor` | `Icon` accepts an icon theme name or absolute image path. |
| categories | `appimage-menu set example.desktop categories 'Office;Utility;'` | `Categories` uses semicolon-separated desktop categories and a trailing semicolon. |
| args | `appimage-menu set example.desktop args '--profile "Work notes" %U'` | `ExecArguments` replaces the entire argument string. The CLI supplies the program path. Include the desired desktop field code for URLs (`%u`, `%U`) or files (`%f`, `%F`). |
| env | `appimage-menu set example.desktop env 'LANG=en_GB.UTF-8 QT_SCALE_FACTOR=1.5'` | `ExecPrefix` stores environment assignments with an automatically added `env ` prefix and trailing space. |

Use `appimage-menu reset <ID> <FIELD>` to remove a single override and synchronize. For instance, `appimage-menu reset example.desktop icon` restores the bundled icon. Setting `appimage-menu set example.desktop args ''` explicitly removes all arguments. Running `appimage-menu reset example.desktop args` restores the generated file or URL placeholder if available.

## Preferences

The same preferences are editable in `~/.config/appimage-menu/config.toml`. Use an absolute directory. For example:

```toml
directory = "/home/alex/Applications"

[apps."example.desktop"]
Name = "My notes"
GenericName = "Personal notebook"
Comment = "Research and writing"
Icon = "accessories-text-editor"
Categories = "Office;"
ExecArguments = '--profile "Work notes" %U'
ExecPrefix = "env LANG=en_GB.UTF-8 "
```

After editing a managed `.desktop` entry in a menu editor, run `appimage-menu sync` to save supported changes to TOML. If you also edit the TOML file directly, sync between edits to avoid conflicts. Run `appimage-menu sync` again to apply your TOML changes.

Saving settings reserializes the TOML and can remove comments. Configuration, state and data paths respect the corresponding XDG environment variables.

## Development

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo fmt --check
```

Tests build temporary SquashFS fixtures with `mksquashfs`, use isolated home directories and simulate systemctl commands. To remove the installed binary, first run `appimage-menu watch disable` if enabled, then `cargo uninstall appimage-menu`.


## Releases

Every PR into `main` must include a **manual** change to `package.version` in `Cargo.toml`. Choose one step based on the change, then run `cargo check` and commit both `Cargo.toml` and `Cargo.lock`. The required **Release version** check validates the change on PR creation and updates, including documentation-only PRs. CI never edits the version.

| Change | Example from 1.2.3 |
| --- | --- |
| Patch — compatible fix | 1.2.4 |
| Minor — compatible feature | 1.3.0 |
| Major — breaking change | 2.0.0 |

The project accepts stable versions only, with no skipped numbers, leading zeroes, prerelease labels or build metadata. If another PR merges first, update your branch and choose the next version from the new base.

After a merge, `main` checks the version again before publishing both Linux archives and `SHA256SUMS`. An existing or higher stable version tag fails the check, including on manual reruns. The publish job also rejects a duplicate tag or published release immediately before uploading. Retry an unfinished draft only for the same commit before its tag exists.
