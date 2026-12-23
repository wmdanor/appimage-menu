use crate::{Config, Paths, archive, clean, menu};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
};

pub struct Image {
    pub path: PathBuf,
    pub id: String,
    pub name: String,
    bundled_name: Option<String>,
    pub version: String,
    stamp: String,
    pub machine: u16,
}

impl Image {
    pub fn read(path: &Path) -> Result<Self> {
        ensure!(
            path.symlink_metadata()?.is_file(),
            "expected a regular file"
        );
        let path = path.canonicalize()?;
        ensure!(
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("appimage"))
                && path.to_str().is_some_and(clean),
            "expected a .AppImage path"
        );
        let mut file = fs::File::open(&path)?;
        let stamp = menu::version(&file.metadata()?);
        let mut header = [0u8; 20];
        file.read_exact_at(&mut header, 0)?;
        let machine = if header[5] == 1 {
            u16::from_le_bytes([header[18], header[19]])
        } else {
            u16::from_be_bytes([header[18], header[19]])
        };
        let bundle = archive::read(&path, &mut file)?;
        let id = bundle
            .desktop
            .context("missing a valid bundled desktop ID")?;
        let name = bundle
            .fields
            .get("Name")
            .cloned()
            .unwrap_or_else(|| id.clone());
        let version = bundle
            .fields
            .get("X-AppImage-Version")
            .cloned()
            .unwrap_or_else(|| "unknown".into());
        let image = Self {
            path,
            id,
            name,
            bundled_name: bundle
                .fields
                .get("Name")
                .filter(|name| !name.trim().is_empty())
                .cloned(),
            version,
            stamp,
            machine,
        };
        image.unchanged()?;
        Ok(image)
    }

    pub fn unchanged(&self) -> Result<()> {
        ensure!(
            self.stamp == menu::version(&self.path.symlink_metadata()?),
            "file changed: {}",
            self.path.display()
        );
        Ok(())
    }
}

fn inventory(config: &Config) -> Result<BTreeMap<String, Vec<Image>>> {
    let mut groups = BTreeMap::<String, Vec<Image>>::new();
    if !config.directory.try_exists()? {
        return Ok(groups);
    }
    for entry in fs::read_dir(&config.directory)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("appimage"))
        {
            match Image::read(&path) {
                Ok(image) => groups.entry(image.id.clone()).or_default().push(image),
                Err(error) => eprintln!("Skipping {}: {error:#}", path.display()),
            }
        }
    }
    Ok(groups)
}

fn unique(mut matches: Vec<Image>) -> Result<Option<Image>> {
    ensure!(
        matches.len() <= 1,
        "ambiguous match: {}. Check appimage-menu list and uninstall by path if needed",
        matches
            .iter()
            .map(|entry| entry.path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(matches.pop())
}

pub fn matching(config: &Config, id: &str) -> Result<Option<Image>> {
    unique(inventory(config)?.remove(id).unwrap_or_default())
}

// A name match is only a suggestion. Callers require an explicit decision
// when the ID changes, including for unattended upgrades.
pub fn candidate(config: &Config, image: &Image) -> Result<Option<Image>> {
    let mut installed = inventory(config)?;
    if let Some(exact) = installed.remove(&image.id) {
        return unique(exact);
    }
    let Some(name) = &image.bundled_name else {
        return Ok(None);
    };
    unique(
        installed
            .into_values()
            .flatten()
            .filter(|entry| entry.bundled_name.as_ref() == Some(name))
            .collect(),
    )
}

pub fn confirm_migration(old: &Image, image: &Image) -> Result<()> {
    ensure!(
        old.bundled_name.is_some() && old.bundled_name == image.bundled_name,
        "desktop ID and name mismatch"
    );
    confirm(&format!(
        "Only the name matches ({}). Verify the publisher. Replace {} and transfer settings from {} to {}?",
        image.name,
        old.path.display(),
        old.id,
        image.id
    ))
}

pub fn inspect(config: &Config, path: &Path) -> Result<()> {
    let image = Image::read(path)?;
    println!(
        "Name: {}\nDesktop ID: {}\nVersion: {}",
        image.name, image.id, image.version
    );
    if let Some(source) = config.github.get(&image.id) {
        println!("GitHub: {} ({})", source.repository, source.asset);
    }
    let matches = inventory(config)?.remove(&image.id).unwrap_or_default();
    println!("Installed matches: {}", matches.len());
    if matches.is_empty()
        && let Some(old) = candidate(config, &image)?
    {
        println!(
            "Name-only match (confirmation required): {} {}",
            old.id,
            old.path.display()
        );
    }
    for existing in matches {
        println!("{}", existing.path.display());
    }
    Ok(())
}

pub fn duplicates(config: &Config) -> Result<()> {
    for (id, images) in inventory(config)? {
        if images.len() > 1 {
            for image in images {
                println!("{id}\t{}", image.path.display());
            }
        }
    }
    Ok(())
}

pub fn confirm(message: &str) -> Result<()> {
    eprint!("{message} [y/N] ");
    io::stderr().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    ensure!(
        matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes"),
        "cancelled"
    );
    Ok(())
}

pub fn import(
    paths: &Paths,
    config: &mut Config,
    path: &Path,
    required: bool,
    yes: bool,
) -> Result<()> {
    let image = Image::read(path)?;
    let previous = candidate(config, &image)?;
    if let Some(old) = &previous {
        ensure!(old.path != image.path, "already installed");
        if old.id != image.id {
            confirm_migration(old, &image)?;
        } else if !yes {
            confirm(&format!(
                "Replace {} with {} ({})?",
                old.path.display(),
                image.path.display(),
                image.id
            ))?;
        }
    } else {
        ensure!(!required, "no installed match for {}", image.id);
    }
    change(paths, config, previous.as_ref(), Some(&image))
}

pub fn uninstall(paths: &Paths, config: &mut Config, target: &str, yes: bool) -> Result<()> {
    let old = if archive::valid_id(target) {
        matching(config, target)?.context("no installed match")?
    } else {
        let old = Image::read(Path::new(target))?;
        ensure!(
            old.path.parent() == Some(config.directory.canonicalize()?.as_path()),
            "outside the managed directory"
        );
        old
    };
    if !yes {
        confirm(&format!("Delete {} ({})?", old.path.display(), old.id))?;
    }
    change(paths, config, Some(&old), None)
}

// Stage on the destination filesystem. Keep the original and a rollback copy
// until the new image and its desktop entry have both been synchronized.
pub fn change(
    paths: &Paths,
    config: &mut Config,
    old: Option<&Image>,
    new: Option<&Image>,
) -> Result<()> {
    ensure!(config.directory.is_dir(), "run appimage-menu init first");
    let folder = config.directory.canonicalize()?;
    let stage = tempfile::tempdir_in(&folder)?;
    let backup = stage.path().join("previous");
    let staged = stage.path().join("incoming.AppImage");
    let destination = if let Some(image) = new {
        image.unchanged()?;
        let target = folder.join(image.path.file_name().context("missing filename")?);
        ensure!(target != image.path, "file already in managed folder");
        ensure!(
            old.is_none_or(|original| original.id == image.id
                || (original.bundled_name.is_some()
                    && original.bundled_name == image.bundled_name)),
            "desktop ID mismatch"
        );
        ensure!(
            old.is_none_or(|original| original.machine == image.machine),
            "CPU architecture mismatch"
        );
        fs::copy(&image.path, &staged)?;
        image.unchanged()?;
        let file = fs::File::open(&staged)?;
        file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        file.sync_all()?;
        ensure!(Image::read(&staged)?.id == image.id, "staged ID mismatch");
        Some(target)
    } else {
        None
    };
    let before = config.clone();
    let launchers = menu::capture(paths, config)?;
    if *config != before || !paths.config.try_exists()? {
        paths.save(config)?;
    }
    let mut next = config.clone();
    let mut renames = BTreeMap::new();
    if let (Some(original), Some(image)) = (old, new)
        && original.id != image.id
    {
        ensure!(
            candidate(config, image)?.is_some_and(|found| found.path == original.path),
            "changed or ambiguous name match"
        );
        ensure!(
            !next.apps.contains_key(&image.id)
                && !next.github.contains_key(&image.id)
                && paths
                    .applications
                    .join(&image.id)
                    .symlink_metadata()
                    .is_err_and(|error| error.kind() == io::ErrorKind::NotFound),
            "the new desktop ID already has settings or a launcher"
        );
        if let Some(settings) = next.apps.get(&original.id).cloned() {
            next.apps.insert(image.id.clone(), settings);
        }
        if let Some(source) = next.github.remove(&original.id) {
            next.github.insert(image.id.clone(), source);
        }
        if launchers
            .get(original.id.strip_suffix(".desktop").unwrap())
            .is_some_and(|fields| {
                fields.get("X-AppImage-Menu-Source").map(Path::new)
                    == Some(
                        config
                            .directory
                            .join(original.path.file_name().unwrap())
                            .as_path(),
                    )
            })
        {
            renames.insert(original.id.clone(), image.id.clone());
        }
    }
    if let Some(original) = old {
        original.unchanged()?;
        ensure!(
            original.path.parent() == Some(folder.as_path()),
            "outside the managed directory"
        );
        fs::rename(&original.path, &backup)?;
    }
    let mut added = false;
    let result = (|| -> Result<()> {
        if let Some(target) = &destination {
            fs::hard_link(&staged, target).with_context(|| {
                format!(
                    "cannot install {} without overwriting another file",
                    target.display()
                )
            })?;
            added = true;
        }
        menu::sync(paths, &next, launchers)?;
        if next != *config {
            paths.save(&next)?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        let recovery = stage.keep();
        let restore = (|| -> Result<()> {
            if added && let Some(target) = &destination {
                ensure!(
                    menu::version(&staged.metadata()?)
                        == menu::version(&target.symlink_metadata()?),
                    "destination changed"
                );
                fs::remove_file(target)?;
            }
            if let Some(original) = old {
                fs::hard_link(&backup, &original.path)?;
            }
            Ok(())
        })();
        if let Err(reason) = restore {
            bail!(
                "{error:#}. Restore failed: {reason:#}. Recovery files: {}",
                recovery.display()
            );
        }
        fs::remove_dir_all(recovery)?;
        let entries = menu::capture(paths, &mut config.clone())?;
        if let Err(reason) = menu::sync(paths, config, entries) {
            eprintln!("Menu refresh after rollback: {reason:#}");
        }
        return Err(error);
    }
    *config = next;
    if let Err(error) = menu::migrate_defaults(&paths.mimeapps, &renames) {
        eprintln!("Installed, but could not migrate MIME defaults: {error:#}");
    }
    if let Some(image) = new {
        image
            .unchanged()
            .context("installed, but source changed and was retained")?;
        fs::remove_file(&image.path).context("installed, but could not remove source")?;
        println!("Installed {}", image.id);
    } else if let Some(original) = old {
        println!("Removed {}", original.id);
    }
    Ok(())
}
