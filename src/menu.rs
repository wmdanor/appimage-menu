use crate::{Config, Fields, Paths, archive, clean, parse_entry, write_changed};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
    process::Command,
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

fn hash_stem(stem: &str) -> bool {
    stem.strip_prefix(PREFIX)
        .is_some_and(|hash| hash.len() == 24 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn owned(fields: &Fields) -> bool {
    fields.contains_key(ID) && fields.contains_key(VERSION)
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
        if path.extension().is_none_or(|ext| ext != "desktop") || !item.file_type()?.is_file() {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            eprintln!("Skipping unreadable {}", path.display());
            continue;
        };
        let fields = parse_entry(&text);
        if owned(&fields) {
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

pub fn version(info: &fs::Metadata) -> String {
    format!(
        "{}:{}:{}:{}",
        info.dev(),
        info.ino(),
        info.ctime() as i128 * 1_000_000_000 + info.ctime_nsec() as i128,
        info.len()
    )
}

pub fn quote(source: &str) -> String {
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

fn prepare(
    paths: &Paths,
    config: &Config,
    path: &Path,
    stem: &str,
    old: Option<&Fields>,
) -> Result<Fields> {
    let source = path.to_str().context("invalid file name")?;
    ensure!(clean(source), "invalid path");
    let mut file = fs::File::open(path)?;
    let info = file.metadata()?;
    let empty = Fields::new();
    if let Some(fields) = old {
        let settings = config.apps.get(&fields[ID]).unwrap_or(&empty);
        let missing_icon = fields
            .get("Icon")
            .map(Path::new)
            .is_some_and(|icon| icon.parent() == Some(&paths.icons) && !icon.is_file());
        if fields.get(ID).is_some_and(|id| archive::valid_id(id))
            && info.mode() & 0o100 != 0
            && fields.get(VERSION) == Some(&version(&info))
            && fields.get(SETTINGS) == Some(&fingerprint(settings))
            && fields
                .get(SOURCE)
                .is_some_and(|previous| previous == source)
            && !missing_icon
        {
            return Ok(fields.clone());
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
    cleanup_icons(paths, stem, bundle.icon.map(|(extension, _)| extension))?;
    Ok(fields)
}

const KEEPASS: &str = "io.github.wmdanor.KeePassWM.desktop";

fn workaround(path: &Path, text: &str) -> bool {
    path.file_name().is_some_and(|name| name == KEEPASS)
        && text.lines().any(|line| line == "X-KeePassWM-AppImage=true")
}

fn available(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error.into()),
        Ok(info) if info.is_file() => Ok(fs::read_to_string(path)
            .is_ok_and(|text| owned(&parse_entry(&text)) || workaround(path, &text))),
        Ok(_) => Ok(false),
    }
}

fn write_launcher(path: &Path, fields: &Fields) -> Result<bool> {
    let mut text = String::from("[Desktop Entry]\n");
    for (key, value) in fields {
        text.push_str(&format!("{key}={value}\n"));
    }
    if path.symlink_metadata().is_ok() {
        ensure!(available(path)?, "unmanaged launcher {}", path.display());
        if fs::read_to_string(path)? == text {
            return Ok(false);
        }
        write_changed(path, text.as_bytes())?;
    } else {
        let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
        file.write_all(text.as_bytes())?;
        file.persist_noclobber(path)?;
    }
    Ok(true)
}

pub fn migrate_defaults(path: &Path, renames: &BTreeMap<String, String>) -> Result<()> {
    if renames.is_empty() || !path.try_exists()? {
        return Ok(());
    }
    let original = fs::read_to_string(path)?;
    let mut updated = String::new();
    for line in original.split_inclusive('\n') {
        if let Some((key, values)) = line.split_once('=')
            && !key.trim_start().starts_with(['#', ';'])
        {
            updated.push_str(key);
            updated.push('=');
            for part in values.split_inclusive(';') {
                let name = part.trim_end_matches(';').trim();
                if let Some(replacement) = renames.get(name) {
                    updated.push_str(&part.replacen(name, replacement, 1));
                } else {
                    updated.push_str(part);
                }
            }
        } else {
            updated.push_str(line);
        }
    }
    if original != updated {
        write_changed(&fs::canonicalize(path)?, updated.as_bytes())?;
    }
    Ok(())
}

fn image_stem(path: &Path) -> String {
    format!(
        "{PREFIX}{}",
        digest(path.file_name().unwrap().as_encoded_bytes())
    )
}

pub fn sync(paths: &Paths, config: &Config, entries: Launchers) -> Result<()> {
    let mut images = Vec::new();
    for item in fs::read_dir(&config.directory)? {
        let item = item?;
        let path = item.path();
        if item.file_type()?.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("appimage"))
        {
            images.push(path);
        }
    }
    // Keep the current ID owner when a second version appears.
    let owners: BTreeSet<_> = entries
        .iter()
        .filter(|(stem, fields)| fields[ID] == format!("{stem}.desktop"))
        .filter_map(|(_, fields)| fields.get(SOURCE).map(Path::new))
        .collect();
    images.sort_by_key(|path| (!owners.contains(path.as_path()), path.clone()));
    fs::create_dir_all(&paths.applications)?;
    let mut claimed = BTreeSet::new();
    let mut active_icons = BTreeSet::new();
    let mut canonical = BTreeSet::new();
    let mut failed = false;
    let mut changed = false;
    for image in images {
        let stem = image_stem(&image);
        let fallback = format!("{stem}.desktop");
        active_icons.insert(stem.clone());
        let previous = entries.iter().find(|(_, fields)| {
            fields
                .get(SOURCE)
                .is_some_and(|source| Path::new(source) == image)
        });
        let fields = match prepare(
            paths,
            config,
            &image,
            &stem,
            previous
                .filter(|(name, _)| !hash_stem(name))
                .map(|(_, fields)| fields),
        ) {
            Ok(fields) => fields,
            Err(error) => {
                eprintln!("{}: {error:#}", image.display());
                failed = true;
                if let Some((old, _)) = previous {
                    claimed.insert(format!("{old}.desktop"));
                }
                continue;
            }
        };
        let id = &fields[ID];
        let name = if archive::valid_id(id)
            && !claimed.contains(id)
            && available(&paths.applications.join(id))?
        {
            id.clone()
        } else {
            fallback.clone()
        };
        ensure!(claimed.insert(name.clone()), "conflicting launcher {name}");
        changed |= write_launcher(&paths.applications.join(&name), &fields)?;
        if name == *id {
            canonical.insert(name);
        }
    }
    // Look up the old ID even when the AppImage filename changed during migration.
    let mut renames = BTreeMap::new();
    for (stem, fields) in &entries {
        let old = format!("{stem}.desktop");
        if hash_stem(stem) && !claimed.contains(&old) && canonical.contains(&fields[ID]) {
            renames.insert(old, fields[ID].clone());
        }
    }
    migrate_defaults(&paths.mimeapps, &renames)?;
    for (stem, fields) in &entries {
        let name = format!("{stem}.desktop");
        if !claimed.contains(&name) {
            let path = paths.applications.join(name);
            if path.symlink_metadata()?.is_file()
                && owned(&parse_entry(&fs::read_to_string(&path)?))
            {
                fs::remove_file(path)?;
                changed = true;
            }
        }
        let icon_stem = fields
            .get(SOURCE)
            .map(Path::new)
            .filter(|path| path.file_name().is_some())
            .map(image_stem)
            .unwrap_or_else(|| stem.clone());
        if hash_stem(&icon_stem) && !active_icons.contains(&icon_stem) {
            cleanup_icons(paths, &icon_stem, None)?;
        }
    }
    if changed {
        let status = Command::new("update-desktop-database")
            .arg(&paths.applications)
            .status()
            .context("install desktop-file-utils to refresh the MIME cache")?;
        ensure!(status.success(), "failed to refresh the MIME cache");
    }
    ensure!(!failed, "some files could not be synchronized");
    Ok(())
}
