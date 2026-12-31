// SPDX-License-Identifier: GPL-3.0-or-later
//! A private, content-addressed snapshot of the installed Typst packages
//! reachable from the manuscript. Never modify a user's package directories.
use super::{
    paper_project::{self, Project},
    paper_scan, preview_root,
};
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::{self, File},
    path::{Path, PathBuf},
};
use typst_syntax::package::{PackageManifest, PackageSpec};

// Avoid loading the Windows shell and COM libraries for every CLI invocation.
// Resolve the user's per-process package locations only on registry access.
#[cfg(windows)]
mod locations {
    use std::{
        env,
        path::{Component, PathBuf, Prefix},
    };

    fn local(name: &str) -> Option<PathBuf> {
        env::var_os(name).map(PathBuf::from).filter(|p| {
            p.is_absolute()
                && matches!(p.components().next(), Some(Component::Prefix(p))
                if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        })
    }

    pub fn data_dir() -> Option<PathBuf> {
        local("APPDATA")
    }
    pub fn cache_dir() -> Option<PathBuf> {
        local("LOCALAPPDATA")
    }
}
#[cfg(not(windows))]
use dirs as locations;

const MAX_PACKAGES: usize = 128;
const MAX_SOURCES: usize = 32 << 20;
const MAX_ENTRIES: usize = 8192;

struct Registry {
    roots: Vec<PathBuf>,
    bytes: usize,
    source_bytes: usize,
    entries: usize,
}

fn directory(
    root: &Path,
    configured: &Value,
    default: impl FnOnce() -> Option<PathBuf>,
) -> Result<Option<PathBuf>> {
    if configured.is_null() {
        return Ok(default().map(|p| p.join("typst/packages")));
    }
    let raw = configured
        .as_str()
        .filter(|p| !p.trim().is_empty())
        .context("Expected a package directory")?;
    let path = root.join(raw.replace("$root", root.to_str().context("Invalid project path")?));
    #[cfg(windows)]
    ensure!(
        matches!(path.components().next(), Some(std::path::Component::Prefix(p))
        if matches!(p.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_))),
        "Select a local package directory"
    );
    Ok(Some(path))
}

fn spec(key: &str) -> Result<PackageSpec> {
    let s: PackageSpec = key
        .parse()
        .map_err(|_| anyhow::anyhow!("Invalid package specification"))?;
    ensure!(
        matches!(s.namespace.as_str(), "local" | "preview") && s.to_string() == key,
        "Expected an exact @local or @preview package version"
    );
    Ok(s)
}

fn plain(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    if std::os::windows::fs::MetadataExt::file_attributes(meta) & 0x400 != 0 {
        return false;
    }
    !meta.is_symlink()
}

impl Registry {
    fn new(root: &Path, options: &Value) -> Result<Self> {
        let roots = [
            directory(root, &options["packagePath"], locations::data_dir)?,
            directory(root, &options["packageCachePath"], locations::cache_dir)?,
        ]
        .into_iter()
        .flatten()
        .collect();
        Ok(Self {
            roots,
            bytes: 512 << 20,
            source_bytes: MAX_SOURCES,
            entries: MAX_ENTRIES,
        })
    }

    // Resolve in Tinymist order: local overrides cache, even for @preview.
    fn resolve(&self, pkg: &PackageSpec) -> Result<(PathBuf, PathBuf)> {
        let rel = Path::new(pkg.namespace.as_str())
            .join(pkg.name.as_str())
            .join(pkg.version.to_string());
        for base in &self.roots {
            let dir = base.join(&rel);
            if dir.try_exists()? {
                ensure!(
                    plain(&base.symlink_metadata()?)
                        && preview_root::plain(base, &dir)
                        && dir.is_dir(),
                    "Unsafe package directory"
                );
                return Ok((dir, rel));
            }
        }
        Err(std::io::Error::from(std::io::ErrorKind::NotFound).into())
    }

    // Length-prefix sorted paths. Hash and stage the same bytes in one pass,
    // including data files a template can access indirectly. Never hard-link
    // mutable inputs into a snapshot.
    fn tree(
        &mut self,
        base: &Path,
        output: Option<&Path>,
        scan: bool,
    ) -> Result<(String, BTreeMap<String, String>)> {
        let initial_bytes = self.bytes;
        let mut pending = vec![(base.to_owned(), 0)];
        let mut inputs = Vec::new();
        let mut sources = BTreeMap::new();
        while let Some((dir, depth)) = pending.pop() {
            ensure!(depth <= 32, "Package nesting exceeds 32");
            for entry in fs::read_dir(dir)? {
                self.entries = self
                    .entries
                    .checked_sub(1)
                    .context("Too many package entries")?;
                let entry = entry?;
                let path = entry.path();
                let meta = path.symlink_metadata()?;
                ensure!(plain(&meta), "Linked package file");
                if meta.is_dir() {
                    pending.push((path, depth + 1));
                    continue;
                }
                ensure!(meta.is_file(), "Not a regular package file");
                let name = paper_project::name(base, &path)?;
                // Reserve the exact byte count before distributing any work.
                let size = usize::try_from(meta.len())?;
                let source = scan && (name == "typst.toml" || name.ends_with(".typ"));
                self.bytes = self
                    .bytes
                    .checked_sub(size)
                    .context("Package assets exceed 512 MiB")?;
                if source {
                    self.source_bytes = self
                        .source_bytes
                        .checked_sub(size)
                        .context("Package sources exceed 32 MiB")?;
                }
                inputs.push((name, path, size, source));
            }
        }
        let results = paper_project::batch(
            &inputs,
            if output.is_some() {
                initial_bytes - self.bytes
            } else {
                0
            },
            |(name, path, size, source)| {
                ensure!(preview_root::plain(base, path), "Linked package file");
                let mut out = output
                    .map(|target| {
                        let dest = target.join(name);
                        fs::create_dir_all(dest.parent().unwrap())?;
                        File::create_new(dest)
                    })
                    .transpose()?;
                let mut sink = std::io::sink();
                let writer: &mut dyn std::io::Write = match out.as_mut() {
                    Some(f) => f,
                    None => &mut sink,
                };
                if *source {
                    let bytes = paper_project::read_file(path, *size)?;
                    ensure!(bytes.len() == *size, "Package file changed while staging");
                    writer.write_all(&bytes)?;
                    Ok((
                        paper_project::digest(&bytes),
                        Some(String::from_utf8(bytes)?),
                    ))
                } else {
                    let mut remaining = *size;
                    let digest =
                        paper_project::transfer(File::open(path)?, writer, &mut remaining)?;
                    ensure!(remaining == 0, "Package file changed while staging");
                    Ok((digest, None))
                }
            },
        )?;
        let mut files = BTreeMap::new();
        for ((name, ..), (digest, text)) in inputs.into_iter().zip(results) {
            if let Some(text) = text {
                sources.insert(name.clone(), text);
            }
            files.insert(name, digest);
        }
        let mut hash = Sha256::new();
        for (name, digest) in files {
            hash.update((name.len() as u64).to_le_bytes());
            hash.update(name.as_bytes());
            hash.update(digest.as_bytes());
        }
        Ok((format!("{:x}", hash.finalize()), sources))
    }

    fn snapshot(&mut self, key: &str, output: Option<&Path>) -> Result<(String, BTreeSet<String>)> {
        let pkg = spec(key)?;
        let (base, rel) = self.resolve(&pkg)?;
        let (digest, sources) = self.tree(&base, output.map(|d| d.join(rel)).as_deref(), true)?;
        let manifest: PackageManifest =
            toml::from_str(sources.get("typst.toml").context("Missing manifest")?)?;
        manifest
            .validate(&pkg)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut todo = vec![
            preview_root::target(&base, &base, &manifest.package.entrypoint)
                .context("Unsafe entrypoint")?,
        ];
        let mut seen = BTreeSet::new();
        let mut dependencies = BTreeSet::new();
        while let Some(file) = todo.pop() {
            if !seen.insert(file.clone()) {
                continue;
            }
            let text = sources
                .get(&paper_project::name(&base, &file)?)
                .context("Missing package source")?;
            for item in paper_scan::scan(text) {
                match item.kind {
                    "package" => {
                        dependencies.insert(item.value);
                    }
                    "import" | "include" => todo.push(
                        preview_root::target(&base, file.parent().unwrap(), &item.value)
                            .context("Unsafe package dependency")?,
                    ),
                    "unresolved"
                        if matches!(item.value.as_str(), "import" | "include" | "eval") =>
                    {
                        anyhow::bail!("Dynamic package dependency")
                    }
                    _ => {}
                }
            }
        }
        Ok((digest, dependencies))
    }
}

pub fn snapshot(
    root: &Path,
    options: &Value,
    project: &mut Project,
    output: Option<&Path>,
) -> Result<Value> {
    if project.package_requests.is_empty() {
        return Ok(json!({}));
    }
    let mut registry = Registry::new(root, options)?;
    let mut digests = BTreeMap::new();
    let mut queue = VecDeque::from(std::mem::take(&mut project.package_requests));
    while let Some(site) = queue.pop_front() {
        let key = site["value"]
            .as_str()
            .context("Invalid package")?
            .to_owned();
        if !project.packages.insert(key.clone()) {
            continue;
        }
        ensure!(
            project.packages.len() <= MAX_PACKAGES,
            "Too many package dependencies"
        );
        match registry.snapshot(&key, output) {
            Ok((digest, dependencies)) => {
                digests.insert(key.clone(), digest);
                for dependency in dependencies {
                    let mut child = site.clone();
                    child["value"] = json!(dependency);
                    child["requiredBy"] = json!(key);
                    queue.push_back(child);
                }
            }
            Err(error) => {
                project.incomplete = true;
                project.unresolved.push(site.clone());
                let mut finding = site;
                finding["origin"] = json!("vez");
                finding["severity"] = json!("warning");
                finding["code"] = json!("VEZ_PACKAGE_UNAVAILABLE");
                // Package roots and manifest excerpts are not report data.
                let reason = if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                {
                    "not installed"
                } else {
                    "cannot verify local files or imports"
                };
                finding["message"] = json!(format!("{key}: {reason}"));
                project.diagnostics.push(finding);
            }
        }
    }
    Ok(json!(digests))
}

pub fn validate_destination(
    root: &Path,
    options: &Value,
    digests: &Value,
    destination: &Path,
) -> Result<()> {
    let Some(digests) = digests.as_object().filter(|d| !d.is_empty()) else {
        return Ok(());
    };
    let registry = Registry::new(root, options)?;
    for key in digests.keys() {
        let (dir, _) = registry.resolve(&spec(key)?)?;
        ensure!(
            !destination.starts_with(dir.canonicalize()?),
            "Cannot write into a package dependency"
        );
    }
    Ok(())
}

pub fn revalidate(root: &Path, options: &Value, report: &Value) -> Result<()> {
    let Some(digests) = report["conditions"]["packageDigests"]
        .as_object()
        .filter(|d| !d.is_empty())
    else {
        return Ok(());
    };
    ensure!(digests.len() <= MAX_PACKAGES, "Invalid package list");
    let mut registry = Registry::new(root, options)?;
    for (key, expected) in digests {
        let (path, _) = registry.resolve(&spec(key)?)?;
        ensure!(
            registry.tree(&path, None, false)?.0
                == expected.as_str().context("Invalid package hash")?,
            "Package changed since inspection: {key}"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_staging_preserves_order_and_isolates_all_bytes() -> Result<()> {
        let project = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let base = project.path();
        fs::create_dir(base.join("lib"))?;
        for n in (0..8).rev() {
            fs::write(base.join(format!("lib/{n}.typ")), format!("= Topic {n}"))?;
        }
        let data = vec![7; 133_337];
        fs::write(base.join("image.bin"), &data)?;
        let mut registry = Registry::new(base, &json!({}))?;
        let plain = registry.tree(base, None, true)?;
        let staged = registry.tree(base, Some(output.path()), true)?;
        assert_eq!(plain, staged);
        assert_eq!(staged.0, registry.tree(base, None, false)?.0);
        fs::write(base.join("image.bin"), "modified")?;
        assert_eq!(fs::read(output.path().join("image.bin"))?, data);
        assert_eq!(registry.tree(output.path(), None, true)?, staged);
        registry.bytes = 1;
        assert!(registry.tree(base, None, false).is_err());
        Ok(())
    }
}
