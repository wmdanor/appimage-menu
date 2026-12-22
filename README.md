# appimage-menu

A Linux CLI for adding type 2 AppImages to the KDE application menu. It reads the bundled desktop entry and icon with `unsquashfs`, marks valid images executable for their owner, and removes generated launchers and icons when the corresponding files disappear. The optional systemd watcher runs the CLI on changes and at login.

## Install

Use Rust 1.89 or newer, Cargo, GNU coreutils and squashfs-tools. On Fedora the archive tools are available via `sudo dnf install squashfs-tools`.

```sh
cargo install --locked --path .
```

Cargo normally installs to `~/.cargo/bin`. Use the full path below if another program shares the name.

### First run

For a new installation, run these commands.

```sh
~/.cargo/bin/appimage-menu init
~/.cargo/bin/appimage-menu list
~/.cargo/bin/appimage-menu watch enable
~/.cargo/bin/appimage-menu watch status
```

The default folder is `~/Programs/AppImages`. Only regular files directly in the selected folder with a case-insensitive `.AppImage` extension are scanned. Use `appimage-menu directory "$HOME/Other Folder"` to select an existing folder. This updates the menu and the active watcher. Move your files separately.

### Switching from the Python script

The two programs manage the same desktop IDs. Stop the previous user units before the first sync. Keep the old script at `~/.local/bin/appimage-menu` for rollback.

```sh
systemctl --user disable --now appimage-menu.path appimage-menu.service
~/.cargo/bin/appimage-menu init
~/.cargo/bin/appimage-menu watch enable
```

On first use, the CLI imports `~/.local/state/appimage-menu/presentation.json` and reads the current generated launchers. It leaves the legacy JSON in place. To switch back, run `~/.cargo/bin/appimage-menu watch disable` followed by `systemctl --user enable --now appimage-menu.path appimage-menu.service`.

## Command reference

Run `appimage-menu --help` for the command list, `appimage-menu --version` for the installed version, and `appimage-menu help set` or `appimage-menu set --help` for full command help. The short form `-h` prints a summary. Nested commands have their own help, for example `appimage-menu watch enable --help`.

### Initialize and inspect

| Command | Effect |
| --- | --- |
| `appimage-menu init` | Create the configured folder and TOML if needed, import existing preferences on first use and sync once. Safe to repeat. |
| `appimage-menu sync` | Capture KMenuEdit changes, refresh managed launchers and icons, and remove entries for missing files. Preferences survive removal. Retry once copying finishes if a file was incomplete. |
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

Run `appimage-menu sync` after editing TOML or KMenuEdit. A sync captures changes from KMenuEdit before applying the CLI command. Sync between editing in KMenuEdit and editing TOML to avoid conflicts. Saving settings reserializes the TOML and can remove comments. Configuration, state and data paths respect the corresponding XDG environment variables.

## Development

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo fmt --check
```

Tests build temporary SquashFS fixtures with `mksquashfs`, use isolated home directories and simulate systemctl commands. To remove the installed binary, first run `appimage-menu watch disable` if enabled, then `cargo uninstall appimage-menu`.
