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
cargo install --locked --git https://github.com/wmdanor/appimage-menu.git --tag v0.1.3 appimage-menu
```

For a local checkout use `cargo install --locked --path .`. Cargo normally installs to `~/.cargo/bin`. Ensure your chosen installation directory is on PATH. Run `appimage-menu --version` to verify it. After changing the binary location, run `appimage-menu watch enable` again if you use automatic sync.

### First run

For a new installation, run these commands.

```sh
appimage-menu init
appimage-menu list
appimage-menu watch enable
appimage-menu watch status
```

The default folder is `~/Programs/AppImages`. The CLI reads bundled metadata with `unsquashfs` and gives the owner permission to run valid images. Only regular files directly in the selected folder with a case-insensitive `.AppImage` extension are scanned. Use `appimage-menu directory "$HOME/Other Folder"` to select an existing folder. This updates the menu and the active watcher. Move your files separately.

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
| `appimage-menu directory "$HOME/Programs/AppImages"` | Save the absolute path of an existing folder, sync it and update the active watcher. Move files separately. Entries for files missing from the new folder are removed. |

### Automatic updates

The `watch` group manages user systemd units. The path unit monitors the selected AppImage directory. Save manual TOML or menu edits with a separate `appimage-menu sync`.

| Command | Effect |
| --- | --- |
| `appimage-menu watch enable` | Synchronize now, install user units and start watching. Also enable a sync at login. Disable the Python units before switching. |
| `appimage-menu watch status` | Inspect watcher and worker states. The watcher normally shows active/waiting. The worker exits after each sync and normally shows inactive/dead and Result=success. |
| `appimage-menu watch disable` | Stop watching and disable login sync. Keep unit files, preferences and launchers for manual sync or reactivation. |

### Customize a launcher

Use `appimage-menu set <ID> <FIELD> <VALUE>` to replace a single setting and synchronize immediately. Replace `example.desktop` with an ID from the first column of `list`. Settings follow the bundled desktop filename across releases. Versions with the same ID share preferences. A changed internal ID requires a new entry.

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
directory = "/home/alex/Programs/AppImages"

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
