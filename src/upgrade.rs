use crate::{
    Config, Paths, archive, github,
    manage::{self, Image},
};
use anyhow::{Context, Result, bail, ensure};
use object::{Object, ObjectSection};
use std::{
    fs,
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn embedded(path: &Path) -> Result<Option<String>> {
    let mut file = fs::File::open(path)?;
    // Only read the ELF runtime. Never map the entire SquashFS payload.
    let size = archive::offset(&mut file)?;
    ensure!(size <= 16 * 1024 * 1024, "oversized ELF runtime");
    file.rewind()?;
    let mut runtime = vec![0; size as usize];
    file.read_exact(&mut runtime)?;
    // ELF allows SHN_UNDEF when there is no section name string table.
    // A named .upd_info section cannot be resolved in that case.
    let names_offset = if runtime.get(4) == Some(&1) { 50 } else { 62 };
    if runtime.get(names_offset..names_offset + 2) == Some(&[0, 0]) {
        return Ok(None);
    }
    let elf = object::File::parse(runtime.as_slice())?;
    let Some(section) = elf.section_by_name(".upd_info") else {
        return Ok(None);
    };
    parse(section.data()?)
}

fn parse(bytes: &[u8]) -> Result<Option<String>> {
    ensure!(bytes.len() <= 65536, "oversized .upd_info");
    let value = std::str::from_utf8(bytes)?.trim_end_matches(char::from(0));
    if value.is_empty() {
        return Ok(None);
    }
    ensure!(
        !value.chars().any(char::is_control),
        "invalid characters in .upd_info"
    );
    let parts: Vec<_> = value.split('|').collect();
    match parts.as_slice() {
        ["zsync", url] => {
            let host = url
                .strip_prefix("https://")
                .or_else(|| url.strip_prefix("http://"))
                .and_then(|rest| rest.split_once('/'))
                .context("expected an HTTP(S) zsync URL")?
                .0;
            ensure!(
                !host.is_empty() && !host.contains('@') && !url.contains(char::is_whitespace),
                "invalid zsync URL"
            );
        }
        ["gh-releases-zsync", owner, repo, tag, pattern] => {
            ensure!(
                !owner.contains('/')
                    && !repo.contains('/')
                    && !tag.is_empty()
                    && !tag.contains(char::is_whitespace)
                    && !pattern.is_empty(),
                "invalid GitHub update information"
            );
            github::Source {
                repository: format!("{owner}/{repo}"),
                asset: pattern.to_string(),
            }
            .validate()?;
        }
        _ => bail!("unsupported or malformed .upd_info"),
    }
    Ok(Some(value.into()))
}

pub fn describe(config: &Config, image: &Image) {
    let source = embedded(&image.path);
    match &source {
        Ok(Some(info)) => println!("Embedded update: {info}"),
        Ok(None) => println!("Embedded update: none"),
        Err(error) => println!("Embedded update: unavailable ({error})"),
    }
    if let Some(manual) = config.github.get(&image.id) {
        println!(
            "Update source: GitHub override {} ({})",
            manual.repository, manual.asset
        );
    } else if matches!(source, Ok(Some(_))) {
        println!("Update source: embedded (.upd_info)");
    } else {
        println!("Update source: none");
    }
}

fn helper(directory: &Path, info: &str) -> Command {
    let mut command = Command::new("timeout");
    command.current_dir(directory).stdin(Stdio::null()).args([
        "--kill-after=5s",
        "900s",
        "appimageupdatetool",
        "--update-info",
        info,
    ]);
    command
}

fn delta(
    old: &Image,
    info: &str,
    directory: &Path,
    check: bool,
    yes: bool,
) -> Result<Option<PathBuf>> {
    println!("{}: embedded {info}", old.id);
    old.unchanged()?;
    let status = helper(directory, info)
        .arg("--check-for-update")
        .arg(&old.path)
        .status()
        .context("install GNU coreutils and appimageupdatetool")?;
    match status.code() {
        Some(0) => {
            println!("Already installed");
            return Ok(None);
        }
        Some(1) => println!("Update available"),
        Some(127) => bail!("install appimageupdatetool on PATH for embedded updates"),
        _ => bail!("appimageupdatetool check failed ({status})"),
    }
    if check {
        return Ok(None);
    }
    if !yes {
        manage::confirm(&format!(
            "Update {} from this embedded source?",
            old.path.display()
        ))?;
    }
    // The helper may overwrite its input or create backup files. Give it only a private copy.
    let copy = directory.join(old.path.file_name().context("invalid source name")?);
    old.unchanged()?;
    fs::copy(&old.path, &copy)?;
    old.unchanged()?;
    let status = helper(directory, info)
        .arg("--overwrite")
        .arg(&copy)
        .status()?;
    ensure!(
        status.success(),
        "appimageupdatetool update failed ({status})"
    );
    Ok(Some(copy))
}

fn one(
    paths: &Paths,
    home: &Path,
    config: &mut Config,
    old: &Image,
    check: bool,
    yes: bool,
) -> Result<()> {
    let id = &old.id;
    let directory = tempfile::tempdir()?;
    let download = if let Some(source) = config.github.get(id) {
        github::download(old, source, directory.path(), check, yes)?
    } else if let Some(info) = embedded(&old.path)? {
        delta(old, &info, directory.path(), check, yes)?
    } else {
        println!("{id}: no embedded update information. See appimage-menu github --help");
        return Ok(());
    };
    let Some(download) = download else {
        return Ok(());
    };
    let image = Image::read(&download)?;
    if image.id != *id {
        manage::confirm_migration(old, &image)?;
    }
    let _lock = paths.lock()?;
    ensure!(
        *config == paths.load(home)?,
        "configuration changed during download"
    );
    let current = manage::matching(config, id)?.context("app removed during download")?;
    ensure!(current.path == old.path, "app moved during download");
    manage::change(paths, config, Some(old), Some(&image))
}

pub fn run(
    paths: &Paths,
    home: &Path,
    config: &mut Config,
    id: Option<String>,
    check: bool,
    yes: bool,
) -> Result<()> {
    let mut installed = manage::inventory(config)?;
    if let Some(selected) = id {
        installed.retain(|key, _| *key == selected);
        ensure!(!installed.is_empty(), "no installed match for {selected}");
    }
    let mut failed = false;
    for (key, images) in installed {
        let result = match images.as_slice() {
            [image] => one(paths, home, config, image, check, yes),
            _ => Err(anyhow::anyhow!(
                "multiple files, run appimage-menu duplicates"
            )),
        };
        if let Err(error) = result {
            eprintln!("{key}: {error:#}");
            failed = true;
        }
    }
    ensure!(!failed, "one or more upgrades failed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn padded_update_strings_and_empty_sections() {
        assert_eq!(parse(&[0; 1024]).unwrap(), None);
        for info in [
            "zsync|https://example.org/Editor.AppImage.zsync",
            "gh-releases-zsync|owner|editor|latest|Editor-*.AppImage.zsync",
            "gh-releases-zsync|owner|editor|continuous|Editor-*.zsync",
        ] {
            let mut padded = info.as_bytes().to_vec();
            padded.resize(1024, 0);
            assert_eq!(parse(&padded).unwrap().as_deref(), Some(info));
        }
    }

    #[test]
    fn malformed_or_unsupported_sources_are_rejected() {
        for info in [
            "other|https://example.org/update",
            "zsync|file:///tmp/info",
            "zsync|https:///missinghost",
            "zsync|https://name:password@example.org/app",
            "zsync|https://example.org/info\0extra",
            "gh-releases-zsync|owner|app|latest",
            "gh-releases-zsync|owner|app||*.zsync",
            "gh-releases-zsync|owner|../repo|latest|*.zsync",
            "gh-releases-zsync|owner|app|latest|../*.zsync",
        ] {
            assert!(parse(info.as_bytes()).is_err(), "{info}");
        }
    }
}
