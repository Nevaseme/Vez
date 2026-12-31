// SPDX-License-Identifier: GPL-3.0-or-later
//! File operations for figures and document templates, shared across hosts.
use super::{figures, preview_root, writing_files};
use anyhow::{Context as _, Result, ensure};
use serde_json::json;
use std::{
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
};

pub const TEMPLATES: [&str; 7] = [
    "Blank",
    "実験レポート",
    "卒業論文",
    "Lab report",
    "Report",
    "Thesis",
    "Slides",
];

pub fn template(kind: &str) -> Result<String> {
    let sections=match kind {
        "Blank"=>return Ok(String::new()),
        "Slides"=>return Ok("#set page(paper: \"presentation-16-9\", margin: 1cm)\n#set text(size: 26pt)\n= Title\n\n#pagebreak()\n= Results\n".into()),
        "実験レポート"=>"目的 原理 実験方法 結果 考察 結論",
        "卒業論文"=>"要旨 序論 研究手法 結果 考察 結論 謝辞",
        "Lab report"=>"Objective Theory Method Results Discussion Conclusion",
        "Report"=>"Introduction Results Conclusion",
        "Thesis"=>"Abstract Introduction Methods Results Discussion Conclusion Acknowledgements",
        _=>anyhow::bail!("Unknown template"),
    };
    let lang = if matches!(kind, "実験レポート" | "卒業論文") {
        r#"lang: "ja", font: ("Noto Serif CJK JP", "Hiragino Mincho ProN", "Yu Mincho", "MS Mincho"), "#
    } else {
        ""
    };
    let outline = if matches!(kind, "Thesis" | "卒業論文") {
        "#outline()\n#pagebreak()\n"
    } else {
        ""
    };
    Ok(format!(
        "#set page(paper: \"a4\", numbering: \"1\")\n#set text({lang}size: 11pt)\n#set heading(numbering: \"1.1\")\n#align(center)[#text(size: 18pt, weight: \"bold\", {})]\n\n{outline}= {}\n\n// #bibliography(\"refs.bib\")\n",
        json!(kind),
        sections.replace(' ', "\n\n= ")
    ))
}

pub fn create_document(file: &Path, text: &str, assets: bool) -> Result<()> {
    let parent = file.parent().context("Missing document folder")?;
    let refs = parent.join("refs.bib");
    let images = parent.join("images");
    if assets {
        ensure!(
            !images.try_exists()? || (preview_root::plain(parent, &images) && images.is_dir()),
            "Invalid images folder"
        );
        ensure!(
            !refs.try_exists()? || (preview_root::plain(parent, &refs) && refs.is_file()),
            "Invalid bibliography"
        );
    }
    writing_files::create(file, &["typ"], text.as_bytes())?;
    if assets {
        if !refs.try_exists()? {
            writing_files::create(&refs, &["bib"], b"")?;
        }
        if !images.try_exists()? {
            fs::create_dir(&images)?;
        }
    }
    Ok(())
}

pub fn image_dir(base: &Path, folder: &str) -> Result<PathBuf> {
    ensure!(
        base.is_absolute() && base.is_dir() && !folder.contains(['\\', ':']),
        "Invalid image folder"
    );
    let mut dir = base.to_path_buf();
    for part in Path::new(folder).components() {
        let Component::Normal(name) = part else {
            anyhow::bail!("Invalid image folder")
        };
        dir.push(name);
        match fs::create_dir(&dir) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e.into()),
            _ => {}
        }
        ensure!(
            preview_root::plain(base, &dir) && dir.is_dir(),
            "Invalid image folder"
        );
    }
    Ok(dir)
}

pub fn image_path(root: &Path, file: &Path, path: &Path) -> Result<String> {
    let parent = file.parent().context("Missing source folder")?;
    ensure!(
        preview_root::plain(root, parent)
            && preview_root::plain(root, path)
            && path.is_file()
            && path.extension().is_some_and(|e| [
                "png", "jpg", "jpeg", "webp", "gif", "svg", "pdf"
            ]
            .iter()
            .any(|ext| e.eq_ignore_ascii_case(ext))),
        "Choose an image in the project. / プロジェクト内の画像を選んでください。"
    );
    let (prefix, rel) = if let Ok(rel) = path.strip_prefix(parent) {
        ("", rel)
    } else {
        ("/", path.strip_prefix(root)?)
    };
    Ok(format!(
        "{prefix}{}",
        rel.to_str()
            .context("Invalid image name")?
            .replace('\\', "/")
    ))
}

pub fn figure(name: &str, caption: &str, label: &str, width: u8) -> Result<String> {
    ensure!(
        label
            .chars()
            .all(|c| c.is_alphanumeric() || "_-:".contains(c)),
        "Use a label without spaces or brackets. / ラベルには空白や括弧を含められません。"
    );
    let caption = if caption.is_empty() {
        String::new()
    } else {
        format!(", caption: {}", json!(caption))
    };
    let label = if label.is_empty() {
        String::new()
    } else {
        format!(" <{label}>")
    };
    Ok(format!(
        "#figure(image({}, width: {width}%){caption}){label}",
        json!(name)
    ))
}

pub fn store_image(
    base: &Path,
    folder: &str,
    at_root: bool,
    bytes: Vec<u8>,
    ext: &str,
    description: Option<(&str, &str)>,
) -> Result<String> {
    ensure!(
        !bytes.is_empty() && bytes.len() <= 64 << 20,
        "Image exceeds 64 MiB or is empty"
    );
    let (bytes, ext) = match ext {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" => (bytes, ext),
        "bmp" | "tiff" | "ico" | "pnm" => (figures::chart_png(&bytes)?, "png"),
        _ => anyhow::bail!("Unsupported image"),
    };
    let dest = image_dir(base, folder)?;
    let mut output = tempfile::NamedTempFile::new_in(&dest)?;
    output.write_all(&bytes)?;
    output.flush()?;
    for n in 1..=10000 {
        let filename = format!("image-{n}.{ext}");
        let file = dest.join(&filename);
        let rel = file
            .strip_prefix(base)?
            .to_str()
            .context("Invalid image path")?
            .replace('\\', "/");
        let rel = if at_root { format!("/{rel}") } else { rel };
        let code = match description {
            Some((caption, label)) => figure(&rel, caption, label, 100)?,
            None => format!("#image({})", json!(rel)),
        };
        if file.try_exists()? {
            continue;
        }
        match output.persist_noclobber(&file) {
            Ok(_) => return Ok(code),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => output = e.file,
            Err(e) => return Err(e.error.into()),
        }
    }
    anyhow::bail!("No available image filename")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn documents_never_overwrite_manuscripts_or_bibliographies() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("本文.typ");
        let refs = tmp.path().join("refs.bib");
        fs::write(&refs, "existing")?;
        let text = template("卒業論文")?;
        create_document(&path, &text, true)?;
        assert!(create_document(&path, "replacement", true).is_err());
        assert_eq!(fs::read_to_string(path)?, text);
        assert_eq!(fs::read_to_string(refs)?, "existing");
        assert!(tmp.path().join("images").is_dir());
        Ok(())
    }

    #[test]
    fn image_copies_respect_project_paths_and_escape_captions() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let base = tmp.path();
        let chapter = base.join("chapters");
        fs::create_dir(&chapter)?;
        let code = store_image(base, "図", true, vec![1, 2, 3], "png", None)?;
        assert_eq!(code, r#"#image("/図/image-1.png")"#);
        let code = store_image(
            base,
            "図",
            true,
            vec![4, 5],
            "png",
            Some(("a\" #text", "fig-1")),
        )?;
        assert_eq!(
            code,
            r#"#figure(image("/図/image-2.png", width: 100%), caption: "a\" #text") <fig-1>"#
        );
        assert_eq!(
            image_path(
                base,
                &chapter.join("本文.typ"),
                &base.join("図/image-1.png")
            )?,
            "/図/image-1.png"
        );
        assert_eq!(fs::read(base.join("図/image-1.png"))?, vec![1, 2, 3]);
        assert!(store_image(base, "図", false, vec![1], "png", Some(("", "bad>"))).is_err());
        assert!(store_image(base, "図", false, vec![1], "bmp", None).is_err());
        assert_eq!(fs::read_dir(base.join("図"))?.count(), 2);
        assert!(image_dir(base, "../escape").is_err());
        Ok(())
    }

    #[test]
    #[ignore = "uses the bundled Tinymist"]
    fn compile_all_document_templates() -> Result<()> {
        let exe = std::env::var_os("VEZ_TEST_TINYMIST").context("Missing test compiler")?;
        let tmp = tempfile::tempdir()?;
        for kind in &TEMPLATES[1..] {
            let file = tmp.path().join(format!("{kind}.typ"));
            create_document(&file, &template(kind)?, *kind != "Slides")?;
            let output = std::process::Command::new(&exe)
                .current_dir(tmp.path())
                .arg("compile")
                .arg(file.file_name().context("Missing template name")?)
                .output()?;
            ensure!(
                output.status.success() && file.with_extension("pdf").is_file(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        Ok(())
    }
}
