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

## Preferences

Use `list` to find the ID in the first column. Settings follow the bundled desktop filename across releases. Two versions with the same ID share preferences. A changed internal ID requires a new entry.

```sh
appimage-menu list
appimage-menu set example.desktop name "My notes"
appimage-menu set example.desktop description "Personal notebook"
appimage-menu set example.desktop args '--profile "Work notes" %U'
appimage-menu set example.desktop env 'LANG=en_GB.UTF-8'
appimage-menu reset example.desktop args
appimage-menu config
```

The other fields are `comment`, `icon` and `categories`. Use `args ''` to explicitly remove the default file or URL argument. Use `reset` to restore a bundled default. The CLI takes care of the executable path. The argument string uses desktop entry syntax.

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
