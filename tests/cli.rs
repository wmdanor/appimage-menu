use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;

struct TestHome {
    home: TempDir,
    folder: PathBuf,
    original: PathBuf,
    newer: PathBuf,
    config: PathBuf,
}

impl TestHome {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("Programs/AppImages");
        fs::create_dir_all(&folder).unwrap();
        Self {
            original: folder.join("Old version.AppImage"),
            newer: folder.join("New version.appimage"),
            config: home.path().join(".config/appimage-menu/config.toml"),
            folder,
            home,
        }
    }
    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_appimage-menu"));
        command
            .env("HOME", self.home.path())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .env_remove("XDG_STATE_HOME");
        command
    }
    fn run(&self, args: &[&str]) -> String {
        let output = self.command().args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
    fn install(&self, name: &str) -> PathBuf {
        let root = self.home.path().join(name);
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join(format!("{name}.desktop")),
            format!("[Desktop Entry]\nName={name}\nType=Application\nExec=AppRun %U\n"),
        )
        .unwrap();
        fs::write(
            root.join(".DirIcon"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        )
        .unwrap();
        let payload = root.with_extension("squashfs");
        assert!(
            Command::new("mksquashfs")
                .arg(&root)
                .arg(&payload)
                .args(["-noappend", "-quiet", "-no-progress", "-processors", "1"])
                .status()
                .unwrap()
                .success()
        );
        // A synthetic type 2 header points to a real SquashFS volume. No executable code.
        let mut bytes = vec![0; 128];
        bytes[..11].copy_from_slice(b"\x7fELF\x02\x01\x01\x00AI\x02");
        bytes[40] = 64;
        bytes[58] = 64;
        bytes[60] = 1;
        bytes.extend(fs::read(payload).unwrap());
        fs::write(&self.original, bytes).unwrap();
        self.sync()
    }
    fn sync(&self) -> PathBuf {
        self.run(&["sync"]);
        let files = self.launchers();
        assert_eq!(files.len(), 1);
        files[0].clone()
    }
    fn launchers(&self) -> Vec<PathBuf> {
        fs::read_dir(self.home.path().join(".local/share/applications"))
            .unwrap()
            .map(|item| item.unwrap().path())
            .collect()
    }
    fn customize(&self) {
        let path = self.install("Example");
        let text = fs::read_to_string(&path)
            .unwrap()
            .replace("Name=Example", "Name=Edited")
            .replace(
                &format!("Exec=\"{}\" %U", self.original.display()),
                &format!(
                    "Exec=env TEST=1 '{}' --profile \"my work\" --other=10%% %U",
                    self.original.display()
                ),
            );
        fs::write(path, text).unwrap();
    }
}
fn field(path: &Path, key: &str) -> String {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{key}=")))
        .unwrap()
        .to_owned()
}
#[test]
fn rename_preserves_arguments() {
    let test = TestHome::new();
    test.customize();
    fs::rename(&test.original, &test.newer).unwrap();
    let path = test.sync();
    assert_eq!(field(&path, "Name"), "Edited");
    assert_eq!(
        field(&path, "Exec"),
        format!(
            "env TEST=1 \"{}\" --profile \"my work\" --other=10%% %U",
            test.newer.display()
        )
    );
}
#[test]
fn removal_cleans_icon_and_launcher() {
    let test = TestHome::new();
    let path = test.install("Example");
    let icon = PathBuf::from(field(&path, "Icon"));
    assert!(icon.exists());
    fs::remove_file(&test.original).unwrap();
    test.run(&["sync"]);
    assert!(!path.exists() && !icon.exists());
}
#[test]
fn missing_icon_is_restored() {
    let test = TestHome::new();
    let icon = PathBuf::from(field(&test.install("Example"), "Icon"));
    fs::remove_file(&icon).unwrap();
    test.sync();
    assert!(icon.exists());
}
#[test]
fn restore_after_removal() {
    let test = TestHome::new();
    test.customize();
    let saved = test.home.path().join("saved");
    fs::rename(&test.original, &saved).unwrap();
    test.run(&["sync"]);
    fs::rename(saved, &test.newer).unwrap();
    let launcher = test.sync();
    assert_eq!(field(&launcher, "Name"), "Edited");
    assert!(field(&launcher, "Exec").ends_with("--profile \"my work\" --other=10%% %U"));
}
#[test]
fn unrelated_app_at_same_path() {
    let test = TestHome::new();
    test.customize();
    let path = test.install("Other");
    assert_eq!(field(&path, "Name"), "Other");
    assert_eq!(
        field(&path, "Exec"),
        format!("\"{}\" %U", test.original.display())
    );
}
#[test]
fn manual_launcher_survives() {
    let test = TestHome::new();
    let manual = test
        .install("Example")
        .with_file_name("local-appimage-manual.desktop");
    fs::write(&manual, "[Desktop Entry]\nName=Manual\n").unwrap();
    test.run(&["sync"]);
    assert_eq!(field(&manual, "Name"), "Manual");
}
#[test]
fn incomplete_copy_is_ignored_until_complete() {
    let test = TestHome::new();
    fs::write(&test.original, [0; 64]).unwrap();
    assert!(
        !test
            .command()
            .arg("sync")
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(test.run(&["list"]).is_empty());
    test.install("Example");
}
#[test]
fn empty_arguments_override_url_code() {
    let test = TestHome::new();
    let path = test.install("Example");
    let text = fs::read_to_string(&path).unwrap().replace(" %U\n", "\n");
    fs::write(&path, text).unwrap();
    fs::rename(&test.original, &test.newer).unwrap();
    assert_eq!(
        field(&test.sync(), "Exec"),
        format!("\"{}\"", test.newer.display())
    );
}
#[test]
fn malformed_legacy_json_is_preserved() {
    let test = TestHome::new();
    let legacy = test
        .home
        .path()
        .join(".local/state/appimage-menu/presentation.json");
    fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    fs::write(&legacy, "{bad").unwrap();
    test.install("Example");
    assert_eq!(fs::read_to_string(legacy).unwrap(), "{bad");
}
#[test]
fn corrupt_launcher_does_not_block_others() {
    let test = TestHome::new();
    let launcher = test.install("Example");
    fs::write(&launcher, [255, 254]).unwrap();
    fs::copy(&test.original, &test.newer).unwrap();
    assert!(
        !test
            .command()
            .arg("sync")
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(test.launchers().len(), 2);
    assert_eq!(fs::read(launcher).unwrap(), [255, 254]);
}
#[test]
fn invalid_toml_preserves_existing_files() {
    let test = TestHome::new();
    let launcher = test.install("Example");
    fs::write(&test.config, "bad = [").unwrap();
    fs::remove_file(&test.original).unwrap();
    assert!(
        !test
            .command()
            .arg("sync")
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(fs::read_to_string(&test.config).unwrap(), "bad = [");
    assert!(launcher.exists());
}
#[test]
fn config_and_cli_roundtrip() {
    let test = TestHome::new();
    let path = test.install("Example");
    test.run(&["set", "Example.desktop", "args", "--flag %U"]);
    assert!(field(&path, "Exec").ends_with("--flag %U"));
    let edited = fs::read_to_string(&test.config)
        .unwrap()
        .replace("--flag", "--custom");
    fs::write(&test.config, edited).unwrap();
    assert!(field(&test.sync(), "Exec").ends_with("--custom %U"));
    test.run(&["reset", "Example.desktop", "args"]);
    assert_eq!(
        field(&path, "Exec"),
        format!("\"{}\" %U", test.original.display())
    );
    let moved = test.home.path().join("Another folder");
    fs::rename(&test.folder, &moved).unwrap();
    test.run(&["directory", moved.to_str().unwrap()]);
    assert!(field(&path, "Exec").contains("Another folder"));
}

#[test]
fn migrate_legacy_launcher_and_json() {
    let test = TestHome::new();
    let launcher = test.install("Example");
    let legacy = test
        .home
        .path()
        .join(".local/state/appimage-menu/presentation.json");
    fs::write(legacy, r#"{"Old.desktop":{"Name":"Previous app"}}"#).unwrap();
    fs::remove_file(&test.config).unwrap();
    let text = fs::read_to_string(&launcher).unwrap();
    let original = text
        .lines()
        .filter(|line| !line.starts_with("X-AppImage-Menu-Generated="))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&launcher, original.replace("Name=Example", "Name=Custom")).unwrap();
    test.run(&["init"]);
    assert_eq!(field(&launcher, "Name"), "Custom");
    assert!(test.run(&["config"]).contains("Previous app"));
}

#[test]
fn watcher_installs_units_for_selected_directory() {
    use std::os::unix::fs::PermissionsExt;
    let test = TestHome::new();
    let home = test.home.path();
    let fake = home.join("systemctl");
    fs::write(
        &fake,
        "#!/bin/sh\nif [ \"$2\" = is-active ]; then exit 3; fi\necho \"$@\" >> \"$HOME/actions\"\n",
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let selected = home.join("Custom folder");
    fs::create_dir(&selected).unwrap();
    test.run(&["directory", selected.to_str().unwrap()]);
    let result = test
        .command()
        .env("PATH", home)
        .args(["watch", "enable"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let units = home.join(".config/systemd/user");
    let watcher = fs::read_to_string(units.join("appimage-menu-rs.path")).unwrap();
    assert!(watcher.contains(&format!("PathChanged={}", selected.display())));
    let actions = fs::read_to_string(home.join("actions")).unwrap();
    assert!(actions.contains("--user enable appimage-menu-rs.path appimage-menu-rs.service"));
    assert!(actions.contains("--user restart appimage-menu-rs.path"));
}

#[test]
fn environment_setting_can_be_reset() {
    let test = TestHome::new();
    let path = test.install("Example");
    test.run(&["set", "Example.desktop", "env", "LANG=en_GB.UTF-8"]);
    assert!(field(&path, "Exec").starts_with("env LANG=en_GB.UTF-8 "));
    test.run(&["reset", "Example.desktop", "env"]);
    assert_eq!(
        field(&path, "Exec"),
        format!("\"{}\" %U", test.original.display())
    );
}

#[test]
fn every_command_has_usage_and_examples() {
    for command in [
        "init",
        "sync",
        "list",
        "config",
        "directory",
        "set",
        "reset",
        "watch",
        "watch enable",
        "watch disable",
        "watch status",
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_appimage-menu"))
            .args(command.split_whitespace())
            .arg("--help")
            .output()
            .unwrap();
        assert!(output.status.success(), "{command}");
        let help = String::from_utf8(output.stdout).unwrap();
        assert!(
            help.contains(&format!("Usage: appimage-menu {command}")),
            "{command}"
        );
        assert!(help.contains("Example"), "{command}");
    }
}
