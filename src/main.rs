mod archive;
mod menu;
mod watcher;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};

type Fields = BTreeMap<String, String>;

#[derive(Parser)]
#[command(
    version,
    about,
    long_about = "Manage AppImage launchers, icons and launch options in Linux application menus.\n\nWorks with menus that read freedesktop.org .desktop entries. Tested on KDE Plasma with KMenuEdit. Automatic sync requires a systemd user session. Run 'appimage-menu sync' for manual updates.",
    after_help = "Quick start:\n  appimage-menu init\n  appimage-menu list\n  appimage-menu watch enable\n\nUse appimage-menu help <command> or <command> --help for details.\nSettings: ~/.config/appimage-menu/config.toml (respects XDG_CONFIG_HOME)."
)]
struct Cli {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Initialize the AppImage folder and configuration, then synchronize once
    ///
    /// Creates the configured directory (default ~/Programs/AppImages). On first
    /// use, imports presentation.json and existing managed launchers. Repeated
    /// runs retain preferences. Use watch enable for automatic updates.
    #[command(after_help = "Example:\n  appimage-menu init")]
    Init,
    /// Save launcher edits and refresh the application menu once
    ///
    /// Scans regular type 2 .AppImage files in the configured directory, marks
    /// them executable for the owner, and updates launchers and icons. Removes
    /// stale managed launchers while keeping preferences. Run after editing
    /// config.toml or a managed .desktop entry. If a copy is incomplete, retry
    /// after it finishes.
    #[command(after_help = "Example:\n  appimage-menu sync")]
    Sync,
    /// List managed launchers with their IDs, names and launch commands
    ///
    /// Prints one tab-separated row per launcher. Use the first column as the ID
    /// for set and reset. Run sync first to include pending folder changes.
    #[command(after_help = "Example:\n  appimage-menu list")]
    List,
    /// Print effective TOML to stdout and the configuration path to stderr
    ///
    /// Edit the file and run sync to apply changes. Before initialization this
    /// shows defaults and any legacy settings. Use init to create the file.
    #[command(after_help = "Example:\n  appimage-menu config")]
    Config,
    /// Select an existing folder, synchronize it and update any active watcher
    ///
    /// Stores the absolute path. Files stay where they are. Launchers for files
    /// absent from the selected folder are removed. Subdirectories are skipped.
    #[command(after_help = "Example:\n  appimage-menu directory \"$HOME/Programs/AppImages\"")]
    Directory {
        /// Existing directory containing AppImages
        path: PathBuf,
    },
    /// Save a per-application override in TOML and synchronize immediately
    ///
    /// Overrides follow the bundled desktop ID across versions. A value replaces
    /// the whole field. Quote values with spaces. For args supply the argument
    /// string only, including %U if you want URLs passed to the application.
    #[command(
        after_help = "Examples:\n  appimage-menu set example.desktop name 'My notes'\n  appimage-menu set example.desktop description 'Note editor'\n  appimage-menu set example.desktop comment 'Research notes'\n  appimage-menu set example.desktop icon accessories-text-editor\n  appimage-menu set example.desktop categories 'Office;Utility;'\n  appimage-menu set example.desktop args '--profile \"Work notes\" %U'\n  appimage-menu set example.desktop args ''\n  appimage-menu set example.desktop env 'LANG=en_GB.UTF-8'"
    )]
    Set {
        /// Desktop ID from the first column of list
        id: String,
        /// Setting to replace
        field: Field,
        /// One shell argument. Use an empty string for args to clear all arguments
        #[arg(allow_hyphen_values = true)]
        value: String,
    },
    /// Remove one override and synchronize immediately
    ///
    /// Restores the generated value for this field and retains other overrides.
    /// Resetting args restores the bundled URL or file placeholder, if available.
    #[command(
        after_help = "Examples:\n  appimage-menu reset example.desktop args\n  appimage-menu reset example.desktop icon"
    )]
    Reset {
        /// Desktop ID from list or an existing TOML section
        id: String,
        /// Setting to restore
        field: Field,
    },
    /// Manage automatic synchronization through user systemd units
    ///
    /// The path unit watches the AppImage directory. The worker runs at login
    /// and on changes, then exits. Use sync after manual configuration edits.
    #[command(
        after_help = "Examples:\n  appimage-menu watch enable\n  appimage-menu watch status\n  appimage-menu watch disable"
    )]
    Watch {
        #[command(subcommand)]
        action: Watch,
    },
}

#[derive(Subcommand)]
enum Watch {
    /// Sync now, install user units and start watching the configured directory
    ///
    /// Enables the watcher and login sync for future sessions. Requires a user
    /// systemd session. Disable the previous Python watcher before switching.
    #[command(after_help = "Example:\n  appimage-menu watch enable")]
    Enable,
    /// Stop the watcher and disable automatic synchronization at login
    ///
    /// Retains configuration, launchers and unit files. Manual sync remains available.
    #[command(after_help = "Example:\n  appimage-menu watch disable")]
    Disable,
    /// Show the watcher and worker states from the user systemd session
    ///
    /// An enabled watcher normally shows active/waiting. Between updates the
    /// worker normally reports inactive/dead and Result=success.
    #[command(after_help = "Example:\n  appimage-menu watch status")]
    Status,
}

#[derive(ValueEnum, Clone)]
enum Field {
    /// Display name in the application menu
    Name,
    /// Short description (GenericName)
    Description,
    /// Longer description or tooltip (Comment)
    Comment,
    /// Theme icon name or absolute image path
    Icon,
    /// Complete desktop argument string, including any %U, %u, %F or %f
    Args,
    /// Semicolon-separated desktop categories with a trailing semicolon
    Categories,
    /// Space-separated KEY=VALUE assignments without the env command
    Env,
}
impl Field {
    fn key(&self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Description => "GenericName",
            Self::Comment => "Comment",
            Self::Icon => "Icon",
            Self::Args => "ExecArguments",
            Self::Categories => "Categories",
            Self::Env => "ExecPrefix",
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
struct Config {
    directory: PathBuf,
    #[serde(default)]
    apps: BTreeMap<String, Fields>,
}
impl Config {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.directory.is_absolute()
                && clean(self.directory.to_str().context("directory must be UTF-8")?),
            "directory must be an absolute, single-line path"
        );
        for (id, values) in &self.apps {
            ensure!(clean(id) && !id.is_empty(), "invalid app ID");
            for (key, value) in values {
                ensure!(
                    menu::editable(key) && clean(value),
                    "invalid setting {id}.{key}"
                );
                ensure!(
                    key != "Name" || !value.trim().is_empty(),
                    "empty name for {id}"
                );
                if key == "ExecPrefix" {
                    ensure!(
                        ["env ", "/usr/bin/env ", "/bin/env "]
                            .iter()
                            .any(|prefix| value.starts_with(prefix))
                            && value.ends_with(' '),
                        "invalid env prefix"
                    );
                }
            }
        }
        Ok(())
    }
}

struct Paths {
    config: PathBuf,
    applications: PathBuf,
    mimeapps: PathBuf,
    icons: PathBuf,
    state: PathBuf,
    units: PathBuf,
}
impl Paths {
    fn new(home: &Path) -> Self {
        let xdg = |key: &str, default: &str| {
            env::var_os(key)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .unwrap_or_else(|| home.join(default))
        };
        let config = xdg("XDG_CONFIG_HOME", ".config");
        let data = xdg("XDG_DATA_HOME", ".local/share");
        Self {
            config: config.join("appimage-menu/config.toml"),
            applications: data.join("applications"),
            mimeapps: config.join("mimeapps.list"),
            icons: data.join("local-appimage-menu/icons"),
            state: xdg("XDG_STATE_HOME", ".local/state").join("appimage-menu"),
            units: config.join("systemd/user"),
        }
    }
    fn load(&self, home: &Path) -> Result<Config> {
        if self.config.try_exists()? {
            return toml::from_str(&fs::read_to_string(&self.config)?)
                .with_context(|| format!("check {}", self.config.display()));
        }
        let legacy = self.state.join("presentation.json");
        let mut config = Config {
            directory: home.join("Programs/AppImages"),
            apps: BTreeMap::new(),
        };
        if legacy.try_exists()? {
            match serde_json::from_slice(&fs::read(&legacy)?) {
                Ok(saved) => config.apps = saved,
                Err(error) => eprintln!(
                    "Ignoring damaged legacy settings at {}: {error}",
                    legacy.display()
                ),
            }
        }
        Ok(config)
    }
    fn save(&self, config: &Config) -> Result<()> {
        config.validate()?;
        write_changed(&self.config, toml::to_string_pretty(config)?.as_bytes())
    }
}

fn clean(value: &str) -> bool {
    !value.contains(['\n', '\r', '\0'])
}

fn write_changed(path: &Path, data: &[u8]) -> Result<()> {
    if fs::read(path).is_ok_and(|old| old == data) {
        return Ok(());
    }
    let parent = path.parent().context("missing parent directory")?;
    fs::create_dir_all(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(data)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    Ok(())
}

fn parse_entry(text: &str) -> Fields {
    let mut fields = Fields::new();
    let mut active = false;
    for line in text.lines() {
        if line.starts_with('[') {
            active = line == "[Desktop Entry]";
            continue;
        }
        if active
            && !line.starts_with('#')
            && let Some((key, value)) = line.split_once('=')
            && clean(value)
        {
            fields.insert(key.to_owned(), value.to_owned());
        }
    }
    fields
}

fn main() -> Result<()> {
    let action = Cli::parse().command;
    let home = PathBuf::from(env::var_os("HOME").context("HOME is required")?);
    let paths = Paths::new(&home);
    let enable = match &action {
        Action::Watch {
            action: Watch::Disable,
        } => return watcher::control(true),
        Action::Watch {
            action: Watch::Status,
        } => return watcher::control(false),
        Action::Watch {
            action: Watch::Enable,
        } => true,
        _ => false,
    };
    fs::create_dir_all(&paths.state)?;
    let lock = fs::File::create(paths.state.join("sync.lock"))?;
    lock.lock()?;
    let mut config = paths.load(&home)?;
    config.validate()?;
    if matches!(action, Action::Config) {
        eprintln!("{}", paths.config.display());
        print!("{}", toml::to_string_pretty(&config)?);
        return Ok(());
    }
    if matches!(action, Action::List) {
        return menu::list(&paths);
    }
    if enable {
        watcher::check_conflicts(&paths)?;
    }
    let before = config.clone();
    let launchers = menu::capture(&paths, &mut config)?;
    match action {
        Action::Directory { path } => {
            config.directory = fs::canonicalize(path).context("choose an existing directory")?
        }
        Action::Init
        | Action::Watch {
            action: Watch::Enable,
        } => fs::create_dir_all(&config.directory)?,
        Action::Set { id, field, value } => {
            let value = if matches!(field, Field::Env) {
                ensure!(
                    !value.trim().is_empty(),
                    "use reset to remove environment variables"
                );
                format!("env {} ", value.trim())
            } else {
                value
            };
            config
                .apps
                .entry(id)
                .or_default()
                .insert(field.key().into(), value);
        }
        Action::Reset { id, field } => {
            config
                .apps
                .get_mut(&id)
                .context("no settings for this ID")?
                .remove(field.key());
        }
        _ => {}
    }
    config.validate()?;
    ensure!(
        config.directory.is_dir(),
        "missing source directory {} (run init)",
        config.directory.display()
    );
    if config != before || !paths.config.try_exists()? {
        paths.save(&config)?;
    }
    let sync_result = menu::sync(&paths, &config, launchers);
    drop(lock);
    if enable || watcher::enabled(&paths) {
        watcher::setup(&paths, &config.directory, enable)?;
    }
    sync_result
}
