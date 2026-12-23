use crate::{Fields, parse_entry};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    process::{Command, Stdio},
};

pub struct Bundle {
    pub desktop: Option<String>,
    pub fields: Fields,
    pub icon: Option<(&'static str, Vec<u8>)>,
}

// Read the embedded filesystem without executing the AppImage runtime.
pub fn offset(file: &mut File) -> Result<u64> {
    let mut header = [0; 64];
    file.read_exact(&mut header)?;
    ensure!(
        &header[..4] == b"\x7fELF" && &header[8..11] == b"AI\x02",
        "expected a type 2 AppImage"
    );
    ensure!(matches!(header[5], 1 | 2), "invalid ELF byte order");
    let number = |bytes: &[u8]| {
        let mut buffer = [0; 8];
        if header[5] == 1 {
            buffer[..bytes.len()].copy_from_slice(bytes);
            u64::from_le_bytes(buffer)
        } else {
            buffer[8 - bytes.len()..].copy_from_slice(bytes);
            u64::from_be_bytes(buffer)
        }
    };
    let (table, sizes) = match header[4] {
        1 => (&header[32..36], &header[46..50]),
        2 => (&header[40..48], &header[58..62]),
        _ => bail!("invalid ELF class"),
    };
    let start = number(table)
        .checked_add(number(&sizes[..2]) * number(&sizes[2..]))
        .context("invalid ELF offset")?;
    file.seek(SeekFrom::Start(start))?;
    let mut block = [0; 96];
    file.read_exact(&mut block)?;
    let used = u64::from_le_bytes(block[40..48].try_into()?);
    ensure!(
        &block[..4] == b"hsqs"
            && used >= 96
            && used <= file.metadata()?.len().saturating_sub(start),
        "incomplete SquashFS image"
    );
    Ok(start)
}

fn extract(path: &Path, start: u64, member: Option<&str>, limit: u64) -> Result<Vec<u8>> {
    let mut command = Command::new("timeout");
    command.args(["15s", "unsquashfs", "-p", "1", "-o", &start.to_string()]);
    if let Some(name) = member {
        command.args(["-cat", "-no-wildcards"]).arg(path).arg(name);
    } else {
        command.args(["-ls", "-max-depth", "1"]).arg(path);
    }
    let mut child = command
        .stdout(Stdio::piped())
        .spawn()
        .context("install coreutils and squashfs-tools")?;
    let mut bytes = Vec::new();
    let result = child
        .stdout
        .take()
        .unwrap()
        .take(limit + 1)
        .read_to_end(&mut bytes);
    let status = child.wait()?;
    result?;
    ensure!(
        bytes.len() as u64 <= limit && status.success(),
        "cannot read {:?}",
        member.unwrap_or("archive directory")
    );
    Ok(bytes)
}

pub fn valid_id(name: &str) -> bool {
    name.ends_with(".desktop")
        && !name.starts_with('.')
        && name.len() <= 255
        && !name.contains('/')
        && !name.chars().any(char::is_control)
}

pub fn read(path: &Path, file: &mut File) -> Result<Bundle> {
    let start = offset(file)?;
    let listing = String::from_utf8(extract(path, start, None, 1024 * 1024)?)?;
    let members: Vec<_> = listing
        .lines()
        .filter_map(|line| line.strip_prefix("squashfs-root/"))
        .collect();
    let desktop = members
        .iter()
        .find(|name| valid_id(name))
        .map(|name| name.to_string());
    let fields = if let Some(name) = &desktop {
        parse_entry(&String::from_utf8_lossy(&extract(
            path,
            start,
            Some(name),
            256 * 1024,
        )?))
    } else {
        Fields::new()
    };
    let mut candidates = vec![".DirIcon".to_string()];
    if let Some(name) = fields.get("Icon") {
        candidates.push(name.clone());
        for extension in ["png", "svg", "xpm"] {
            candidates.push(format!("{name}.{extension}"));
        }
    }
    for name in &members {
        if [".png", ".svg", ".xpm"]
            .iter()
            .any(|suffix| name.ends_with(*suffix))
            && !candidates.iter().any(|item| item == name)
        {
            candidates.push(name.to_string());
        }
    }
    let mut icon = None;
    for name in candidates
        .iter()
        .filter(|name| members.contains(&name.as_str()))
        .take(12)
    {
        let Ok(bytes) = extract(path, start, Some(name), 8 * 1024 * 1024) else {
            continue;
        };
        let extension = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            "png"
        } else if bytes.starts_with(b"/* XPM */") {
            "xpm"
        } else if bytes.windows(4).take(4096).any(|part| part == b"<svg") {
            "svg"
        } else {
            continue;
        };
        icon = Some((extension, bytes));
        break;
    }
    Ok(Bundle {
        desktop,
        fields,
        icon,
    })
}

#[test]
fn only_plain_desktop_filenames_are_accepted() {
    assert!(valid_id("io.github.wmdanor.KeePassWM.desktop"));
    for name in [
        "",
        ".hidden.desktop",
        "../foo.desktop",
        "/tmp/foo.desktop",
        "dir/app.desktop",
        "app.Desktop",
        "app.desktop\nmore.desktop",
        "app.desktop.bak",
    ] {
        assert!(!valid_id(name), "{name:?}");
    }
}
