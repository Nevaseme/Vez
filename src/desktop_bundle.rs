// SPDX-License-Identifier: GPL-3.0-or-later
//! Read-only native bundles share one profile resolver between CLI and editor.
//! Discovery is read-only, including "vez capabilities". Prepare only on launch.
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) struct Bundle {
    #[allow(dead_code)] // Used by the native CLI launcher.
    pub editor: PathBuf,
    pub profile: PathBuf,
    config: PathBuf,
    resources: PathBuf,
    #[allow(dead_code)] // Used by the editor's update dialog.
    pub version: String,
}

fn ordinary(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_file())
}

fn directory(path: &Path) -> Result<()> {
    if let Err(error) = fs::create_dir(path)
        && error.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(error.into());
    }
    ensure!(
        path.symlink_metadata()?.is_dir(),
        "Invalid Vez profile directory"
    );
    Ok(())
}

fn seed(source: &Path, to: &Path) -> Result<()> {
    if ordinary(to) {
        return Ok(());
    }
    ensure!(ordinary(source), "Missing bundled default");
    let mut file = tempfile::NamedTempFile::new_in(to.parent().context("Invalid destination")?)?;
    std::io::copy(&mut fs::File::open(source)?, &mut file)?;
    if let Err(error) = file.persist_noclobber(to)
        && !ordinary(to)
    {
        return Err(error.error.into());
    }
    Ok(())
}

fn copy_tree(from: &Path, to: &Path, depth: u32) -> Result<()> {
    ensure!(
        depth < 16 && from.symlink_metadata()?.is_dir(),
        "Invalid bundled extension"
    );
    for item in fs::read_dir(from)? {
        let item = item?;
        let target = to.join(item.file_name());
        if item.file_type()?.is_dir() {
            fs::create_dir(&target)?;
            copy_tree(&item.path(), &target, depth + 1)?;
        } else {
            ensure!(
                item.file_type()?.is_file(),
                "Invalid bundled extension member"
            );
            fs::copy(item.path(), target)?;
        }
    }
    Ok(())
}

impl Bundle {
    pub fn discover(bin: &Path) -> Result<Option<Self>> {
        #[cfg(unix)]
        {
            Self::resolve(bin, cfg!(target_os = "macos"), |key| {
                std::env::var_os(key).map(PathBuf::from)
            })
        }
        #[cfg(not(unix))]
        {
            let _ = bin;
            Ok(None)
        }
    }

    fn resolve(
        bin: &Path,
        mac: bool,
        env: impl Fn(&str) -> Option<PathBuf>,
    ) -> Result<Option<Self>> {
        let Some(parent) = bin.parent() else {
            return Ok(None);
        };
        let resources = if mac && bin.ends_with("Contents/MacOS") {
            parent.join("Resources/vez")
        } else if !mac && bin.ends_with("bin") {
            parent.join("share/vez")
        } else {
            return Ok(None);
        };
        let marker = resources.join("desktop.json");
        if !marker.try_exists()? {
            return Ok(None);
        }
        ensure!(
            ordinary(&marker) && marker.metadata()?.len() <= 4096,
            "Invalid Vez bundle marker"
        );
        let info: serde_json::Value = serde_json::from_slice(&fs::read(&marker)?)?;
        let version = info["version"].as_str().context("Missing Vez version")?;
        ensure!(
            info["format"] == "vez-desktop/1"
                && version.len() <= 32
                && version.split('.').count() == 3
                && version
                    .split('.')
                    .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
            "Unsupported Vez desktop bundle"
        );
        for name in ["zed", "cli", "vez", "tinymist", "vez-pdf"] {
            ensure!(ordinary(&bin.join(name)), "Missing bundled {name}");
        }
        ensure!(
            ordinary(&resources.join("profile/extensions/installed/typst/extension.wasm")),
            "Missing bundled Typst extension"
        );
        let home = env("HOME")
            .filter(|p| p.is_absolute())
            .context("Missing home directory")?;
        let (editor, profile, mut config) = if mac {
            let app = parent.parent().context("Missing application bundle")?;
            ensure!(
                app.extension().is_some_and(|e| e == "app") && ordinary(&parent.join("Info.plist")),
                "Invalid Vez application bundle"
            );
            let profile = home.join("Library/Application Support/Vez");
            // LaunchServices must receive the .app. Passing the executable
            // would make the development launcher create a log next to it.
            (app.to_owned(), profile.clone(), profile.join("config"))
        } else {
            let base = |key: &str, default: &str| {
                env(key)
                    .filter(|p| p.is_absolute())
                    .unwrap_or_else(|| home.join(default))
                    .join("vez")
            };
            (
                bin.join("zed"),
                base("XDG_DATA_HOME", ".local/share"),
                base("XDG_CONFIG_HOME", ".config"),
            )
        };
        if profile == config {
            config = profile.join("config")
        }
        Ok(Some(Self {
            editor,
            profile,
            config,
            resources,
            version: version.to_owned(),
        }))
    }

    pub fn prepare(&self) -> Result<()> {
        let source = self.resources.join("profile");
        let config_link = self.profile.join("config");
        for directory_path in [&self.profile, &self.config] {
            fs::create_dir_all(directory_path.parent().context("Invalid profile")?)?;
            directory(directory_path)?;
        }
        if config_link != self.config {
            #[cfg(unix)]
            if let Err(error) = std::os::unix::fs::symlink(&self.config, &config_link)
                && error.kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err(error.into());
            }
            ensure!(
                fs::read_link(&config_link)? == self.config,
                "Vez configuration directory conflict"
            );
        }
        for file in ["settings.json", "keymap.json"] {
            seed(&source.join("config").join(file), &self.config.join(file))?;
        }
        let extensions = self.profile.join("extensions");
        let installed = extensions.join("installed");
        directory(&extensions)?;
        directory(&installed)?;
        let typst = installed.join("typst");
        if typst.symlink_metadata().is_err() {
            let stage = tempfile::Builder::new()
                .prefix(".typst-")
                .tempdir_in(&extensions)?;
            copy_tree(&source.join("extensions/installed/typst"), stage.path(), 0)?;
            if let Err(error) = fs::rename(stage.path(), &typst)
                && !ordinary(&typst.join("extension.wasm"))
            {
                return Err(error.into());
            }
        }
        ensure!(
            typst.symlink_metadata()?.is_dir() && ordinary(&typst.join("extension.wasm")),
            "Invalid existing Typst extension"
        );
        if fs::read_dir(&installed)?.take(2).count() == 1 {
            seed(
                &source.join("extensions/index.json"),
                &extensions.join("index.json"),
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(root: &Path, mac: bool) -> Result<PathBuf> {
        let (bin, assets) = if mac {
            let base = root.join("Vez.app/Contents");
            fs::create_dir_all(&base)?;
            fs::write(base.join("Info.plist"), "plist")?;
            (base.join("MacOS"), base.join("Resources/vez"))
        } else {
            (root.join("bin"), root.join("share/vez"))
        };
        fs::create_dir_all(&bin)?;
        fs::create_dir_all(&assets)?;
        for tool in ["zed", "cli", "vez", "tinymist", "vez-pdf"] {
            fs::write(bin.join(tool), "bin")?
        }
        fs::write(
            assets.join("desktop.json"),
            r#"{"format":"vez-desktop/1","version":"0.3.17"}"#,
        )?;
        for name in [
            "config/settings.json",
            "config/keymap.json",
            "extensions/index.json",
            "extensions/installed/typst/extension.wasm",
            "extensions/installed/typst/grammars/typst.wasm",
        ] {
            let path = assets.join("profile").join(name);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, "default")?;
        }
        Ok(bin)
    }

    #[test]
    fn apple_launch_uses_bundle_and_only_initializes_on_demand() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let bin = fixture(tmp.path(), true)?;
        let home = tmp.path().join("home");
        let bundle = Bundle::resolve(&bin, true, |_| Some(home.clone()))?.unwrap();
        assert_eq!(bundle.editor, tmp.path().join("Vez.app"));
        assert_eq!(bundle.profile, home.join("Library/Application Support/Vez"));
        assert_eq!(bundle.version, "0.3.17");
        assert!(!home.exists());
        bundle.prepare()?;
        let settings = bundle.config.join("settings.json");
        let extension = bundle
            .profile
            .join("extensions/installed/typst/extension.wasm");
        assert_eq!(fs::read_to_string(&extension)?, "default");
        fs::write(&settings, "user config")?;
        fs::write(&extension, "user extension")?;
        bundle.prepare()?;
        assert_eq!(fs::read_to_string(settings)?, "user config");
        assert_eq!(fs::read_to_string(extension)?, "user extension");
        assert!(!bin.join("zed_dev.log").exists());
        Ok(())
    }

    #[test]
    fn xdg_bundle_and_private_trials_remain_separate() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let bin = fixture(tmp.path(), false)?;
        assert!(Bundle::discover(&tmp.path().join("app"))?.is_none());
        let settings = tmp.path().join("config root");
        let bundle = Bundle::resolve(&bin, false, |k| match k {
            "XDG_CONFIG_HOME" => Some(settings.clone()),
            "XDG_DATA_HOME" => Some(PathBuf::from("relative-path")),
            _ => Some(tmp.path().join("home")),
        })?
        .unwrap();
        assert_eq!(bundle.profile, tmp.path().join("home/.local/share/vez"));
        assert_eq!(bundle.config, settings.join("vez"));
        assert_eq!(bundle.editor, bin.join("zed"));
        #[cfg(unix)]
        {
            bundle.prepare()?;
            bundle.prepare()?;
            assert_eq!(fs::read_link(bundle.profile.join("config"))?, bundle.config);
            assert_eq!(
                fs::read_to_string(bundle.config.join("keymap.json"))?,
                "default"
            );
        }
        fs::remove_file(bin.join("cli"))?;
        assert!(Bundle::resolve(&bin, false, |_| Some(tmp.path().to_path_buf())).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn existing_config_link_cannot_redirect_seeding() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let bin = fixture(tmp.path(), false)?;
        let home = tmp.path().join("home");
        let bundle =
            Bundle::resolve(&bin, false, |key| (key == "HOME").then(|| home.clone()))?.unwrap();
        fs::create_dir_all(&bundle.profile)?;
        let other = tmp.path().join("other");
        fs::create_dir(&other)?;
        std::os::unix::fs::symlink(&other, bundle.profile.join("config"))?;
        assert!(bundle.prepare().is_err());
        assert!(!other.join("settings.json").exists());
        Ok(())
    }
}
