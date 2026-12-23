use anyhow::{Context, Result, ensure};
use semver::Version;
use serde::Deserialize;
use std::{env, fs, path::Path, process::Command};

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

fn latest() -> Result<Version> {
    let response = Command::new("curl")
        .args([
            "--disable",
            "--fail",
            "--silent",
            "--show-error",
            "--max-time",
            "30",
            "https://api.github.com/repos/wmdanor/appimage-menu/releases/latest",
        ])
        .output()
        .context("install curl to check GitHub releases")?;
    ensure!(
        response.status.success(),
        "GitHub release lookup failed: {}",
        String::from_utf8_lossy(&response.stderr).trim()
    );
    let release: Release = serde_json::from_slice(&response.stdout)?;
    let version = Version::parse(
        release
            .tag_name
            .strip_prefix('v')
            .context("expected a v-prefixed tag")?,
    )?;
    ensure!(
        !release.draft && !release.prerelease && version.pre.is_empty() && version.build.is_empty(),
        "expected a stable release tag"
    );
    Ok(version)
}

#[derive(Deserialize)]
struct CargoInstalls {
    v1: std::collections::BTreeMap<String, Vec<String>>,
}

fn cargo_root(executable: &Path) -> Result<&Path> {
    let root = executable
        .parent()
        .and_then(Path::parent)
        .context("missing installation root")?;
    ensure!(
        executable == root.join("bin/appimage-menu"),
        "unexpected executable path"
    );
    let manifest: CargoInstalls = toml::from_str(&fs::read_to_string(root.join(".crates.toml"))?)?;
    let tracked = manifest.v1.iter().any(|(package, binaries)| {
        package.starts_with("appimage-menu ") && binaries.iter().any(|name| name == "appimage-menu")
    });
    ensure!(tracked, "Cargo does not track appimage-menu here");
    Ok(root)
}

pub fn run(check: bool) -> Result<()> {
    let installed = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let available = latest()?;
    println!("Installed: v{installed}  Latest release: v{available}");
    if available <= installed {
        println!("No newer release available.");
        return Ok(());
    }
    if check {
        println!("Update available: https://github.com/wmdanor/appimage-menu/releases/latest");
        return Ok(());
    }
    let executable = env::current_exe()?;
    let root = cargo_root(&executable)
        .context("update requires a Cargo installation. For standalone binaries download the latest GitHub archive")?;
    let status = Command::new("cargo")
        .current_dir(root)
        .args([
            "install",
            "--locked",
            "--git",
            "https://github.com/wmdanor/appimage-menu.git",
            "--tag",
        ])
        .arg(format!("v{available}"))
        .arg("--root")
        .arg(root)
        .arg("appimage-menu")
        .status()
        .context("could not start cargo install")?;
    ensure!(status.success(), "cargo install failed ({status})");
    Ok(())
}
