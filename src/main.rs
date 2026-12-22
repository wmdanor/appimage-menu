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
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Create the configuration, import existing preferences and sync once
    Init,
    /// Refresh launchers and capture edits from KMenuEdit
    Sync,
    /// Print installed application IDs, names and commands
    List,
    /// Show the effective TOML configuration and its location
    Config,
    /// Select the watched folder and rebuild launchers
    Directory { path: PathBuf },
    /// Override a menu field for an application ID (see list)
    Set {
        id: String,
        field: Field,
        #[arg(allow_hyphen_values = true)]
        value: String,
    },
    /// Restore a field's bundled default
    Reset { id: String, field: Field },
    /// Manage event-driven synchronization in the user systemd session
    Watch { action: Watch },
}
#[derive(ValueEnum, Clone)]
enum Watch {
    Enable,
    Disable,
    Status,
}

#[derive(ValueEnum, Clone)]
enum Field {
    Name,
    Description,
    Comment,
    Icon,
    Args,
    Categories,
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
