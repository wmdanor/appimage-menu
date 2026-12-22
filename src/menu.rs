use crate::{Config, Fields, Paths, archive, clean, parse_entry, write_changed};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
};

const PREFIX: &str = "local-appimage-";
const ID: &str = "X-AppImage-Menu-Id";
const VERSION: &str = "X-AppImage-Menu-ImageVersion";
const DEFAULT_ARGS: &str = "X-AppImage-Menu-DefaultArguments";
const GENERATED: &str = "X-AppImage-Menu-Generated";
const SETTINGS: &str = "X-AppImage-Menu-Settings";
const SOURCE: &str = "X-AppImage-Menu-Source";
const ICONS: [&str; 3] = ["png", "svg", "xpm"];
pub type Launchers = BTreeMap<String, Fields>;

pub fn editable(key: &str) -> bool {
    if matches!(
        key,
        "Name" | "Comment" | "GenericName" | "Icon" | "Categories" | "ExecArguments" | "ExecPrefix"
    ) {
        return true;
    }
    key.split_once('[').is_some_and(|(base, locale)| {
        matches!(base, "Name" | "Comment" | "GenericName")
            && locale.ends_with(']')
            && !locale.contains(['=', '\r', '\n', '\0'])
    })
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))[..24].to_owned()
}
fn fingerprint(fields: &Fields) -> String {
    digest(&serde_json::to_vec(fields).expect("string map"))
}

fn preferences(fields: &Fields, icons: &Path) -> Fields {
    let mut result = Fields::new();
    for (key, value) in fields {
        if !editable(key) || matches!(key.as_str(), "ExecArguments" | "ExecPrefix") {
            continue;
        }
        if key == "Icon"
            && (Path::new(value).parent() == Some(icons) || value == "application-x-executable")
        {
            continue;
        }
        result.insert(key.clone(), value.clone());
    }
    if let Some(command) = fields.get("Exec") {
        // Preserve the exact argument suffix, including quoting, literal %% and an empty override.
        let lower = command.to_ascii_lowercase();
        for (index, _) in lower.match_indices(".appimage") {
            let end = index + ".appimage".len();
            let rest = command[end..]
                .strip_prefix(['\'', '"'])
                .unwrap_or(&command[end..]);
            if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
                continue;
            }
            let arguments = rest.trim_start();
            if fields.get(DEFAULT_ARGS).map(String::as_str) != Some(arguments) {
                result.insert("ExecArguments".into(), arguments.to_owned());
            }
            if ["env ", "/bin/env ", "/usr/bin/env "]
                .iter()
                .any(|prefix| command.starts_with(prefix))
            {
                let directory = fields
                    .get(SOURCE)
                    .and_then(|source| Path::new(source).parent())
                    .and_then(Path::to_str);
                if let Some(position) = directory
                    .and_then(|folder| command.find(folder))
                    .or_else(|| command.find(" /").map(|index| index + 1))
                {
                    let prefix = command[..position].trim_end_matches(['\'', '"']);
                    if prefix.ends_with(' ') {
                        result.insert("ExecPrefix".into(), prefix.to_string());
                    }
                }
            }
            break;
        }
    }
    result
}

fn managed(stem: &str) -> bool {
    stem.strip_prefix(PREFIX)
        .is_some_and(|hash| hash.len() == 24 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn existing(paths: &Paths) -> Result<Launchers> {
    let mut entries = Launchers::new();
    if !paths.applications.try_exists()? {
        return Ok(entries);
    }
    for item in fs::read_dir(&paths.applications)? {
        let item = item?;
        let path = item.path();
        let Some(stem) = path.file_stem().and_then(|name| name.to_str()) else {
            continue;
        };
        if !managed(stem)
            || path.extension().is_none_or(|ext| ext != "desktop")
            || !item.file_type()?.is_file()
        {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            eprintln!("Skipping unreadable {}", path.display());
            continue;
        };
        let fields = parse_entry(&text);
        if fields.contains_key(ID) && fields.contains_key("Exec") {
            entries.insert(stem.to_owned(), fields);
        }
    }
    Ok(entries)
}

pub fn list(paths: &Paths) -> Result<()> {
    for fields in existing(paths)?.values() {
        println!(
            "{}\t{}\t{}",
            fields[ID],
            fields.get("Name").map_or("", String::as_str),
            fields["Exec"]
        );
    }
    Ok(())
}

pub fn capture(paths: &Paths, config: &mut Config) -> Result<Launchers> {
    let entries = existing(paths)?;
    let mut ordered = Vec::new();
    for (stem, fields) in &entries {
        let modified = paths
            .applications
            .join(format!("{stem}.desktop"))
            .metadata()?
            .modified()?;
        ordered.push((modified, fields));
    }
    ordered.sort_by_key(|(modified, _)| *modified);
    for (_, fields) in ordered {
        let settings = preferences(fields, &paths.icons);
        let id = &fields[ID];
        match fields.get(GENERATED) {
            Some(previous) if previous != &fingerprint(&settings) => {
                config.apps.insert(id.clone(), settings);
            }
            None => {
                config.apps.entry(id.clone()).or_default().extend(settings);
            }
            _ => {}
        }
    }
    Ok(entries)
}

fn version(info: &fs::Metadata) -> String {
    format!(
        "{}:{}:{}:{}",
        info.dev(),
        info.ino(),
        info.ctime() as i128 * 1_000_000_000 + info.ctime_nsec() as i128,
        info.len()
    )
}

fn quote(source: &str) -> String {
    let mut output = String::from("\"");
    for character in source.chars() {
        match character {
            '%' => output.push('%'),
            '\\' => output.push_str("\\\\\\"),
            '"' | '$' | '`' => output.push_str("\\\\"),
            _ => {}
        }
        output.push(character);
    }
    output.push('"');
    output
}

fn cleanup_icons(paths: &Paths, stem: &str, keep: Option<&str>) -> Result<()> {
    for extension in ICONS {
        if Some(extension) != keep {
            let file = paths.icons.join(format!("{stem}.{extension}"));
            if file.try_exists()? {
                fs::remove_file(file)?;
            }
        }
    }
    Ok(())
}

fn register(
    paths: &Paths,
    config: &Config,
    path: &Path,
    stem: &str,
    old: Option<&Fields>,
) -> Result<()> {
    let source = path.to_str().context("invalid file name")?;
    ensure!(clean(source), "invalid path");
    let launcher = paths.applications.join(format!("{stem}.desktop"));
    ensure!(
        old.is_some() || !launcher.try_exists()?,
        "unmanaged or unreadable launcher"
    );
    let mut file = fs::File::open(path)?;
    let info = file.metadata()?;
    let empty = Fields::new();
    if let Some(fields) = old {
        let settings = config.apps.get(&fields[ID]).unwrap_or(&empty);
        let missing_icon = fields
            .get("Icon")
            .map(Path::new)
            .is_some_and(|icon| icon.parent() == Some(&paths.icons) && !icon.is_file());
        if fields.get(VERSION) == Some(&version(&info))
            && fields.get(SETTINGS) == Some(&fingerprint(settings))
            && fields
                .get(SOURCE)
                .is_some_and(|previous| previous == source)
            && !missing_icon
        {
            return Ok(());
        }
    }
    let bundle = archive::read(path, &mut file)?;
    ensure!(
        version(&path.symlink_metadata()?) == version(&info),
        "file changed during extraction"
    );
    if info.mode() & 0o100 == 0 {
        file.set_permissions(fs::Permissions::from_mode(info.mode() | 0o100))?;
    }
    let id = bundle.desktop.unwrap_or_else(|| format!("{stem}.desktop"));
    let settings = config.apps.get(&id).unwrap_or(&empty);
    let mut fields = Fields::new();
    fields.insert(
        "Name".into(),
        path.file_stem().unwrap().to_string_lossy().into_owned(),
    );
    fields.insert("Type".into(), "Application".into());
    fields.insert("Categories".into(), "Utility;".into());
    fields.insert(
        "Terminal".into(),
        (bundle
            .fields
            .get("Terminal")
            .is_some_and(|value| value == "true"))
        .to_string(),
    );
    for (key, value) in &bundle.fields {
        if matches!(key.as_str(), "StartupWMClass" | "MimeType")
            || (editable(key) && !matches!(key.as_str(), "Icon" | "ExecArguments" | "ExecPrefix"))
        {
            fields.insert(key.clone(), value.clone());
        }
    }
    let default = bundle
        .fields
        .get("Exec")
        .and_then(|command| {
            command
                .split_whitespace()
                .find(|token| matches!(*token, "%U" | "%u" | "%F" | "%f"))
        })
        .unwrap_or("");
    let mut command = settings.get("ExecPrefix").cloned().unwrap_or_default() + &quote(source);
    let arguments = settings
        .get("ExecArguments")
        .map_or(default, String::as_str);
    if !arguments.is_empty() {
        command.push(' ');
        command.push_str(arguments);
    }
    fields.insert("Exec".into(), command);
    let icon = if let Some((extension, bytes)) = &bundle.icon {
        let destination = paths.icons.join(format!("{stem}.{extension}"));
        write_changed(&destination, bytes)?;
        destination.display().to_string()
    } else {
        "application-x-executable".into()
    };
    fields.insert("Icon".into(), icon);
    for (key, value) in settings {
        if !matches!(key.as_str(), "ExecArguments" | "ExecPrefix") {
            fields.insert(key.clone(), value.clone());
        }
    }
    fields.insert(ID.into(), id);
    fields.insert(DEFAULT_ARGS.into(), default.to_owned());
    fields.insert(SOURCE.into(), source.to_owned());
    fields.insert(VERSION.into(), version(&file.metadata()?));
    fields.insert(SETTINGS.into(), fingerprint(settings));
    fields.insert(
        GENERATED.into(),
        fingerprint(&preferences(&fields, &paths.icons)),
    );
    let mut text = String::from("[Desktop Entry]\n");
    for (key, value) in fields {
        text.push_str(&format!("{key}={value}\n"));
    }
    write_changed(&launcher, text.as_bytes())?;
    cleanup_icons(paths, stem, bundle.icon.map(|(extension, _)| extension))
}

pub fn sync(paths: &Paths, config: &Config, entries: Launchers) -> Result<()> {
    let mut present = BTreeSet::new();
    let mut failed = false;
    for item in fs::read_dir(&config.directory)? {
        let item = item?;
        let path = item.path();
        if !item.file_type()?.is_file()
            || !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("appimage"))
        {
            continue;
        }
        let stem = format!("{PREFIX}{}", digest(item.file_name().as_encoded_bytes()));
        present.insert(stem.clone());
        if let Err(error) = register(paths, config, &path, &stem, entries.get(&stem)) {
            eprintln!("{}: {error:#}", path.display());
            failed = true;
        }
    }
    for stem in entries.keys().filter(|stem| !present.contains(*stem)) {
        fs::remove_file(paths.applications.join(format!("{stem}.desktop")))?;
        cleanup_icons(paths, stem, None)?;
    }
    ensure!(!failed, "some files could not be synchronized");
    Ok(())
}
