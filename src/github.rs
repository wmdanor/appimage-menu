use crate::{
    Config, Paths,
    manage::{self, Image},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io,
    path::Path,
    process::{Command, Stdio},
};

#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub repository: String,
    pub asset: String,
}
impl Source {
    pub fn validate(&self) -> Result<()> {
        let valid = |part: &str| {
            !part.is_empty()
                && !matches!(part, "." | "..")
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
        };
        ensure!(
            self.repository
                .split_once('/')
                .is_some_and(|(owner, repo)| valid(owner) && valid(repo)),
            "expected owner/repository"
        );
        ensure!(
            !self.asset.contains('/') && !self.asset.chars().any(char::is_control),
            "expected an asset filename pattern"
        );
        glob::Pattern::new(&self.asset)?;
        Ok(())
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    digest: Option<String>,
    size: u64,
}

fn api(repository: &str, endpoint: &str) -> Command {
    let mut command = Command::new("curl");
    command
        .args([
            "--disable",
            "--silent",
            "--show-error",
            "--fail",
            "--location",
            "--proto",
            "=https",
            "--globoff",
        ])
        .arg(format!(
            "https://api.github.com/repos/{repository}/releases/{endpoint}"
        ));
    command
}
fn digest(file: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(file)?, &mut hash)?;
    Ok(format!("sha256:{:x}", hash.finalize()))
}

fn compatible(name: &str, machine: u16) -> bool {
    let name = name.to_ascii_lowercase().replace("x86_64", "amd64");
    name.split(|character: char| !character.is_ascii_alphanumeric())
        .all(|part| match part {
            "arm64" | "aarch64" => machine == 183,
            "amd64" | "x64" => machine == 62,
            "i386" | "i686" | "x86" => machine == 3,
            "armv7" | "armhf" => machine == 40,
            _ => true,
        })
}

fn one(
    paths: &Paths,
    home: &Path,
    config: &mut Config,
    id: &str,
    source: &Source,
    check: bool,
    yes: bool,
) -> Result<()> {
    let Some(old) = manage::matching(config, id)? else {
        println!("{id}: not installed, skipping");
        return Ok(());
    };
    let response = api(&source.repository, "latest")
        .args(["--max-time", "30"])
        .output()
        .context("install curl")?;
    ensure!(
        response.status.success(),
        "release lookup failed: {}",
        String::from_utf8_lossy(&response.stderr)
    );
    let release: Release = serde_json::from_slice(&response.stdout)?;
    ensure!(
        !release.draft && !release.prerelease && !release.tag_name.chars().any(char::is_control),
        "invalid stable release"
    );
    let pattern = glob::Pattern::new(&source.asset)?;
    let matches: Vec<_> = release
        .assets
        .iter()
        .filter(|asset| {
            pattern.matches(&asset.name)
                && compatible(&asset.name, old.machine)
                && asset.name.to_ascii_lowercase().ends_with(".appimage")
        })
        .collect();
    ensure!(
        matches.len() == 1,
        "expected one AppImage matching {}, found {}",
        source.asset,
        matches.len()
    );
    let asset = matches[0];
    ensure!(
        !asset.name.starts_with('.')
            && !asset.name.contains(['/', '\\'])
            && !asset.name.chars().any(char::is_control),
        "invalid asset name"
    );
    let expected = asset
        .digest
        .as_deref()
        .context("missing GitHub SHA-256 digest")?;
    ensure!(
        expected
            .strip_prefix("sha256:")
            .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit())),
        "invalid SHA-256"
    );
    println!(
        "{id}: {} {} / {}",
        source.repository, release.tag_name, asset.name
    );
    if digest(&old.path)? == expected {
        println!("Already installed");
        return Ok(());
    }
    println!(
        "Different build (installed version: {}). Version order unknown.",
        old.version
    );
    if check {
        return Ok(());
    }
    if !yes {
        manage::confirm(&format!(
            "Replace {} with this release?",
            old.path.display()
        ))?;
    }
    let directory = tempfile::tempdir()?;
    let download = directory.path().join(&asset.name);
    let status = api(&source.repository, &format!("assets/{}", asset.id))
        .args([
            "--max-time",
            "900",
            "--header",
            "Accept: application/octet-stream",
            "--max-filesize",
        ])
        .arg(asset.size.to_string())
        .stdout(Stdio::from(File::create(&download)?))
        .status()?;
    ensure!(
        status.success()
            && download.metadata()?.len() == asset.size
            && digest(&download)? == expected,
        "release download or SHA-256 verification failed"
    );
    let image = Image::read(&download)?;
    if image.id != id {
        manage::confirm_migration(&old, &image)?;
    }
    let _lock = paths.lock()?;
    ensure!(
        *config == paths.load(home)?,
        "configuration changed during download"
    );
    let current = manage::matching(config, id)?.context("app removed during download")?;
    ensure!(current.path == old.path, "app moved during download");
    manage::change(paths, config, Some(&old), Some(&image))
}

pub fn upgrade(
    paths: &Paths,
    home: &Path,
    config: &mut Config,
    id: Option<String>,
    check: bool,
    yes: bool,
) -> Result<()> {
    let mut sources = config.github.clone();
    if let Some(selected) = id {
        sources.retain(|key, _| *key == selected);
    }
    ensure!(
        !sources.is_empty(),
        "no matching sources. See appimage-menu github --help"
    );
    let mut failed = false;
    for (key, source) in sources {
        if let Err(error) = one(paths, home, config, &key, &source, check, yes) {
            eprintln!("{key}: {error:#}");
            failed = true;
        }
    }
    ensure!(!failed, "one or more upgrades failed");
    Ok(())
}
