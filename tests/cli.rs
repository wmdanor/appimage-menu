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
        self.bundle(name, name);
        self.sync()
    }
    fn bundle(&self, stem: &str, name: &str) {
        let root = self.home.path().join(stem);
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join(format!("{stem}.desktop")),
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
        bytes[18] = 62; // Synthetic x86_64 ELF header, never executed.
        bytes[40] = 64;
        bytes[58] = 64;
        bytes[60] = 1;
        bytes.extend(fs::read(payload).unwrap());
        fs::write(&self.original, bytes).unwrap();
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
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "desktop")
            })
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
    test.run(&["sync"]);
    // Both images get a fallback because the canonical file is unreadable.
    assert_eq!(test.launchers().len(), 3);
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
        "update",
        "open",
        "handler",
        "install",
        "replace",
        "uninstall",
        "duplicates",
        "inspect",
        "upgrade",
        "github",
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

#[test]
fn migrate_hash_and_defaults_without_duplicates() {
    use sha2::{Digest, Sha256};
    let test = TestHome::new();
    let launcher = test.install("Example.App");
    assert_eq!(launcher.file_name().unwrap(), "Example.App.desktop");
    let hash = format!(
        "{:x}",
        Sha256::digest(test.original.file_name().unwrap().as_encoded_bytes())
    );
    let old = format!("local-appimage-{}.desktop", &hash[..24]);
    let legacy = launcher.with_file_name(&old);
    fs::rename(&launcher, &legacy).unwrap();
    let defaults = test.home.path().join(".config/mimeapps.list");
    fs::write(&defaults,format!("[Added Associations]\ntext/plain={old};Other.desktop;\n[Default Applications]\ntext/plain={old}\n")).unwrap();
    assert_eq!(test.sync(), launcher);
    assert!(!legacy.exists());
    assert_eq!(
        fs::read_to_string(defaults).unwrap(),
        "[Added Associations]\ntext/plain=Example.App.desktop;Other.desktop;\n[Default Applications]\ntext/plain=Example.App.desktop\n"
    );
    assert!(launcher.with_file_name("mimeinfo.cache").exists());
}

#[test]
fn duplicate_owner_is_stable_and_survivor_promoted() {
    let test = TestHome::new();
    let launcher = test.install("Example");
    fs::copy(&test.original, &test.newer).unwrap();
    test.run(&["sync"]);
    assert_eq!(test.launchers().len(), 2);
    assert_eq!(
        field(&launcher, "X-AppImage-Menu-Source"),
        test.original.to_str().unwrap()
    );
    fs::remove_file(&test.original).unwrap();
    assert_eq!(test.sync(), launcher);
    assert_eq!(
        field(&launcher, "X-AppImage-Menu-Source"),
        test.newer.to_str().unwrap()
    );
}

#[test]
fn manual_files_and_dangling_symlinks_block_the_canonical_name() {
    let test = TestHome::new();
    let path = test.install("Example");
    fs::write(&path, "[Desktop Entry]\nName=Manual\nExec=true\n").unwrap();
    test.run(&["sync"]);
    assert_eq!(field(&path, "Name"), "Manual");
    assert_eq!(test.launchers().len(), 2);
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink("missing", &path).unwrap();
    test.run(&["sync"]);
    assert!(path.is_symlink());
    fs::remove_file(&test.original).unwrap();
    test.run(&["sync"]);
    assert_eq!(test.launchers(), vec![path]);
}

#[test]
fn migrate_only_the_marked_keepass_workaround() {
    let test = TestHome::new();
    let path = test.install("io.github.wmdanor.KeePassWM");
    fs::write(
        &path,
        "[Desktop Entry]\nName=Manual\nNoDisplay=true\nX-KeePassWM-AppImage=true\n",
    )
    .unwrap();
    assert_eq!(test.sync(), path);
    assert_eq!(field(&path, "Name"), "io.github.wmdanor.KeePassWM");
    assert!(!fs::read_to_string(path).unwrap().contains("NoDisplay"));
}

#[test]
fn hidden_id_falls_back_to_hash() {
    let test = TestHome::new();
    let path = test.install(".hidden");
    assert!(
        path.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("local-appimage-")
    );
    assert_eq!(
        field(&path, "X-AppImage-Menu-Id"),
        path.file_name().unwrap().to_str().unwrap()
    );
}

#[test]
fn initial_folder_is_created_and_saved_only_once() {
    let test = TestHome::new();
    fs::remove_dir(&test.folder).unwrap();
    assert!(test.run(&["config"]).contains("/Applications\""));
    test.run(&["init", "--directory", "~/My Apps"]);
    assert!(test.home.path().join("My Apps").is_dir());
    test.run(&["init"]);
    assert!(test.run(&["config"]).contains("/My Apps\""));
    assert!(!test.home.path().join("Applications").exists());
    assert!(
        !test
            .command()
            .args(["init", "--directory", "other"])
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn update_installs_only_newer_stable_tags_in_the_same_cargo_root() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let bin = root.join("bin");
    fs::create_dir(&bin).unwrap();
    let executable = bin.join("appimage-menu");
    fs::copy(env!("CARGO_BIN_EXE_appimage-menu"), &executable).unwrap();
    for (program, body) in [
        (
            "curl",
            r#"echo "{\"tag_name\":\"$TAG\",\"draft\":false,\"prerelease\":false}""#,
        ),
        ("cargo", r#"echo "$@" > "$HOME/args""#),
    ] {
        let script = bin.join(program);
        fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(script, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let run = |tag: &str, extra: &[&str]| {
        Command::new(&executable)
            .env("PATH", &bin)
            .env("HOME", root)
            .env("TAG", tag)
            .arg("update")
            .args(extra)
            .output()
            .unwrap()
            .status
            .success()
    };
    let args = root.join("args");
    assert!(run("v99.0.0", &["--check"]));
    assert!(!run("v99.0.0", &[]));
    fs::write(
        root.join(".crates.toml"),
        r#"[v1]
"appimage-menu 0.2.0 (test)" = ["appimage-menu"]"#,
    )
    .unwrap();
    assert!(!run("v99.0.0-beta", &[]));
    assert!(run("v0.0.1", &[]));
    assert!(!args.exists());
    assert!(run("v99.0.0", &[]));
    assert_eq!(
        fs::read_to_string(args).unwrap().trim(),
        format!(
            "install --locked --git https://github.com/wmdanor/appimage-menu.git --tag v99.0.0 --root {} appimage-menu",
            root.display()
        )
    );
    assert!(!root.join(".config").exists());
}

fn tool(test: &TestHome, name: &str, body: &str) -> Command {
    use std::os::unix::fs::PermissionsExt;
    let home = test.home.path();
    let script = home.join(name);
    fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(script, fs::Permissions::from_mode(0o755)).unwrap();
    let mut command = test.command();
    command.env("PATH", format!("{}:/usr/bin:/bin", home.display()));
    command
}

#[test]
fn install_replace_and_uninstall_keep_arguments() {
    let test = TestHome::new();
    test.customize();
    let file = test.home.path().join("Completely different.AppImage");
    fs::copy(&test.original, &file).unwrap();
    let path = file.to_str().unwrap();
    assert!(
        test.run(&["inspect", path])
            .contains("Installed matches: 1")
    );
    assert!(
        !test
            .command()
            .args(["install", path])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(file.exists() && test.original.exists());
    test.run(&["replace", "--yes", path]);
    assert!(!file.exists() && !test.original.exists());
    let installed = test.folder.join(file.file_name().unwrap());
    assert!(installed.exists());
    let launchers = test.launchers();
    assert_eq!(launchers.len(), 1);
    assert_eq!(field(&launchers[0], "Name"), "Edited");
    assert!(field(&launchers[0], "Exec").contains("--profile \"my work\""));
    fs::copy(&installed, &file).unwrap();
    test.run(&["uninstall", "Example.desktop", "--yes"]);
    assert!(!installed.exists() && test.launchers().is_empty());
    test.run(&["install", path]);
    assert_eq!(field(&test.sync(), "Name"), "Edited");
    assert!(installed.exists() && !file.exists());
}

#[test]
fn unrelated_collision_and_duplicate_ids_are_preserved() {
    let test = TestHome::new();
    test.install("First");
    let incoming = test.home.path().join(test.original.file_name().unwrap());
    fs::rename(&test.original, &incoming).unwrap();
    test.install("Second");
    assert!(
        !test
            .command()
            .arg("install")
            .arg(&incoming)
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(incoming.exists());
    assert!(test.run(&["list"]).contains("Second.desktop"));
    fs::copy(&test.original, &test.newer).unwrap();
    assert_eq!(test.run(&["duplicates"]).lines().count(), 2);
    assert!(
        !test
            .command()
            .args(["uninstall", "Second.desktop", "--yes"])
            .output()
            .unwrap()
            .status
            .success()
    );
    test.run(&["uninstall", "--yes", test.newer.to_str().unwrap()]);
    assert!(test.original.exists() && !test.newer.exists());
}

#[test]
fn failed_sync_restores_previous_file_and_launcher() {
    let test = TestHome::new();
    test.install("Example");
    let incoming = test.home.path().join("replacement.AppImage");
    fs::copy(&test.original, &incoming).unwrap();
    let result = tool(&test, "update-desktop-database", "exit 1")
        .args(["replace", "--yes"])
        .arg(&incoming)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(incoming.exists() && test.original.exists());
    assert!(!test.folder.join("replacement.AppImage").exists());
    assert!(test.run(&["list"]).contains("Old version.AppImage"));
}

#[test]
fn kde_chooses_register_then_replace_and_honors_cancel() {
    let test = TestHome::new();
    test.install("Fixture");
    let incoming = test.home.path().join("download.AppImage");
    fs::rename(&test.original, &incoming).unwrap();
    let dialog = |code: &str| {
        let output = tool(
            &test,
            "kdialog",
            r#"echo "$@" > "$HOME/dialog"
exit "$CHOICE""#,
        )
        .env("CHOICE", code)
        .arg("open")
        .arg(&incoming)
        .output()
        .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        fs::read_to_string(test.home.path().join("dialog")).unwrap()
    };
    assert!(dialog("2").contains("--no-label Register"));
    assert!(incoming.exists());
    assert!(dialog("1").contains("--no-label Register"));
    let first = test.folder.join("download.AppImage");
    fs::rename(&first, &test.original).unwrap();
    fs::copy(&test.original, &incoming).unwrap();
    assert!(dialog("1").contains("--no-label Replace"));
    assert!(first.exists() && !incoming.exists() && !test.original.exists());
}

#[test]
fn github_checks_sha256_and_identity_before_replacing() {
    use sha2::{Digest, Sha256};
    let test = TestHome::new();
    test.install("Wrong");
    let payload = test.home.path().join("payload");
    fs::rename(&test.original, &payload).unwrap();
    test.install("Expected");
    test.run(&[
        "github",
        "Expected.desktop",
        "trusted/project",
        "*.AppImage",
    ]);
    let run = |check: bool, valid: bool| {
        let bytes = fs::read(&payload).unwrap();
        let checksum = if valid {
            format!("{:x}", Sha256::digest(&bytes))
        } else {
            "0".repeat(64)
        };
        let json = serde_json::json!({"tag_name":"v2","draft":false,"prerelease":false,"assets":[
            {"name":"Tool-x86_64.AppImage","size":bytes.len(),"digest":format!("sha256:{checksum}"),"id":17},
            {"name":"Tool-arm64.AppImage","size":23,"id":18}
        ]});
        tool(
            &test,
            "curl",
            r#"case "$*" in
        *trusted/project/releases/latest*) echo "$RELEASE";;
        *trusted/project/releases/assets/17*) cat "$HOME/payload"; touch "$HOME/downloaded";;
        *) exit 3;;
        esac"#,
        )
        .env("RELEASE", json.to_string())
        .args(["upgrade", if check { "--check" } else { "--yes" }])
        .output()
        .unwrap()
    };
    assert!(run(true, true).status.success());
    assert!(!test.home.path().join("downloaded").exists());
    assert!(!run(false, true).status.success());
    let mut bytes = fs::read(&test.original).unwrap();
    bytes[100] = 1;
    fs::write(&payload, bytes).unwrap();
    assert!(!run(false, false).status.success());
    assert!(test.original.exists());
    let result = run(false, true);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!test.original.exists());
    assert!(test.folder.join("Tool-x86_64.AppImage").exists());
    assert!(
        String::from_utf8(run(true, true).stdout)
            .unwrap()
            .contains("Already installed")
    );
}

#[test]
fn changed_id_requires_explicit_consent_and_migrates_preferences() {
    let test = TestHome::new();
    test.bundle("new", "Example");
    let incoming = test.home.path().join("renamed.AppImage");
    fs::rename(&test.original, &incoming).unwrap();
    test.customize();
    test.run(&["github", "Example.desktop", "trusted/project", "*.AppImage"]);
    let defaults = test.home.path().join(".config/mimeapps.list");
    fs::write(
        &defaults,
        "[Default Applications]\ntext/plain=Example.desktop;\n",
    )
    .unwrap();
    assert!(
        !test
            .command()
            .args(["replace", "--yes"])
            .arg(&incoming)
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(test.original.exists() && incoming.exists());
    let result = tool(
        &test,
        "kdialog",
        r#"echo "$@" > "$HOME/dialog"
exit 1"#,
    )
    .arg("open")
    .arg(&incoming)
    .output()
    .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let message = fs::read_to_string(test.home.path().join("dialog")).unwrap();
    assert!(
        message.contains("Previous ID: Example.desktop") && message.contains("New ID: new.desktop")
    );
    let launcher = test.sync();
    assert_eq!(launcher.file_name().unwrap(), "new.desktop");
    assert_eq!(field(&launcher, "Name"), "Edited");
    assert!(field(&launcher, "Exec").contains("--profile \"my work\""));
    assert!(test.run(&["config"]).contains("[github.\"new.desktop\"]"));
    assert!(
        fs::read_to_string(defaults)
            .unwrap()
            .contains("text/plain=new.desktop;")
    );
}

#[test]
fn handler_can_be_removed_without_touching_other_entries() {
    let test = TestHome::new();
    test.install("Example");
    let home = test.home.path();
    let xml = home.join(".local/share/mime/packages/appimage-menu.xml");
    let entry = home.join(".local/share/applications/appimage-menu-open.desktop");
    tool(&test, "update-mime-database", "exit 0");
    let mut command = tool(&test, "kdialog", "exit 0");
    command.args(["handler", "enable"]);
    assert!(command.output().unwrap().status.success());
    assert!(fs::read_to_string(&entry).unwrap().contains("open -- %f"));
    assert!(xml.is_file());
    fs::write(&entry, "unmanaged").unwrap();
    assert!(!command.output().unwrap().status.success());
    assert_eq!(fs::read_to_string(&entry).unwrap(), "unmanaged");
    fs::remove_file(&entry).unwrap();
    assert!(
        tool(&test, "kdialog", "exit 0")
            .args(["handler", "disable"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(!xml.exists());
    assert_eq!(test.launchers().len(), 1);
}

// Extend the synthetic ELF with a string table and a padded .upd_info section.
// The SquashFS volume starts immediately after the three section headers.
fn with_update_info(test: &TestHome, info: &str) {
    test.bundle("Editor", "Editor");
    let original = fs::read(&test.original).unwrap();
    let mut data = vec![0u8; 512 + 3 * 64];
    data[..64].copy_from_slice(&original[..64]);
    data[40..48].copy_from_slice(&512u64.to_le_bytes());
    data[52] = 64;
    data[60] = 3;
    data[62] = 1;
    let names = b"\0.shstrtab\0.upd_info\0";
    data[64..64 + names.len()].copy_from_slice(names);
    data[128..128 + info.len()].copy_from_slice(info.as_bytes());
    for (start, name, kind, offset, size) in [
        (576, 1, 3, 64u64, names.len() as u64),
        (640, 11, 1, 128u64, 384u64),
    ] {
        data[start] = name;
        data[start + 4] = kind;
        data[start + 24..start + 32].copy_from_slice(&offset.to_le_bytes());
        data[start + 32..start + 40].copy_from_slice(&size.to_le_bytes());
    }
    data.extend_from_slice(&original[128..]);
    fs::write(&test.original, data).unwrap();
    test.sync();
}

#[test]
fn embedded_update_uses_private_copy_and_retains_launch_options() {
    let test = TestHome::new();
    let info = "gh-releases-zsync|owner|repo|continuous|Editor-*.AppImage.zsync";
    with_update_info(&test, info);
    test.run(&["set", "Editor.desktop", "args", "--work %U"]);
    let original = fs::read(&test.original).unwrap();
    let inspection = test.run(&["inspect", test.original.to_str().unwrap()]);
    assert!(inspection.contains(info), "{inspection}");
    let command = |mode: &str, args: &[&str]| {
        tool(
            &test,
            "appimageupdatetool",
            r#"
test "$1" = "--update-info" && test "$2" = "$INFO" || exit 12
case "$3" in
--check-for-update) exit 1;;
--overwrite)
    test "$4" != "$ORIGINAL" || exit 13
    printf updated >> "$4"
    test "$MODE" = success || exit 2;;
*) exit 14;;
esac"#,
        )
        .env("INFO", info)
        .env("MODE", mode)
        .env("ORIGINAL", &test.original)
        .args(args)
        .output()
        .unwrap()
    };
    let check = command("check", &["upgrade", "--check"]);
    assert!(check.status.success());
    assert!(
        String::from_utf8(check.stdout)
            .unwrap()
            .contains("Update available")
    );
    assert_eq!(fs::read(&test.original).unwrap(), original);
    assert!(!command("failure", &["upgrade", "--yes"]).status.success());
    assert_eq!(fs::read(&test.original).unwrap(), original);
    let updated = command("success", &["upgrade", "Editor.desktop", "--yes"]);
    assert!(
        updated.status.success(),
        "{}",
        String::from_utf8_lossy(&updated.stderr)
    );
    assert!(fs::read(&test.original).unwrap().ends_with(b"updated"));
    assert!(test.run(&["list"]).contains("--work %U"));
}

#[test]
fn manual_override_wins_and_removal_restores_direct_zsync() {
    let test = TestHome::new();
    with_update_info(&test, "zsync|https://example.org/current.zsync");
    test.run(&["github", "Editor.desktop", "owner/repo", "*.AppImage"]);
    let inspect = || test.run(&["inspect", test.original.to_str().unwrap()]);
    assert!(inspect().contains("Update source: GitHub override"));
    tool(
        &test,
        "appimageupdatetool",
        r#"touch "$HOME/helper-called"
exit 0"#,
    );
    let response = tool(
        &test,
        "curl",
        r#"echo "$@" > "$HOME/request"
exit 22"#,
    )
    .args(["upgrade", "--check"])
    .output()
    .unwrap();
    assert!(!response.status.success());
    let home = test.home.path();
    assert!(
        fs::read_to_string(home.join("request"))
            .unwrap()
            .contains("owner/repo/releases/latest")
    );
    assert!(!home.join("helper-called").exists());
    test.run(&["github", "Editor.desktop"]);
    assert!(inspect().contains("Update source: embedded"));
    let checked = tool(
        &test,
        "appimageupdatetool",
        r#"test "$2" = "zsync|https://example.org/current.zsync" || exit 4
exit 0"#,
    )
    .args(["upgrade", "--check"])
    .output()
    .unwrap();
    assert!(checked.status.success());
    assert!(
        String::from_utf8(checked.stdout)
            .unwrap()
            .contains("Already installed")
    );
}

#[test]
fn no_metadata_does_not_invoke_any_updater() {
    let test = TestHome::new();
    test.install("Plain");
    let output = test.run(&["upgrade", "--check"]);
    assert!(
        output.contains("no embedded update information"),
        "{output}"
    );
}
