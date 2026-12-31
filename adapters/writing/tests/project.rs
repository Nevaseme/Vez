// SPDX-License-Identifier: GPL-3.0-or-later
#![cfg(feature = "project")]
use anyhow::Result;
use std::fs;
use vez_writing::project::Manuscript;

#[test]
fn corrections_and_citations_use_the_unsaved_snapshot() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let file = root.join("本文.typ");
    let other = root.join("章.typ");
    let bib = root.join("refs.yaml");
    fs::write(&file, "old text")?;
    fs::write(&other, "値 <fig-test>")?;
    fs::write(
        &bib,
        "study:\n  type: article\n  title: 研究\n  date: 2025\n",
    )?;
    let text = "#include \"章.typ\"\n#bibliography(\"refs.yaml\")\n😀 @fig-tset";
    let at = text.find("tset").unwrap();
    let doc = Manuscript::new(root, &file, None, text.to_owned(), at..at)?;
    let edits = doc.corrections()?;
    let fix = edits.iter().find(|e| e.text == "😀 @fig-test").unwrap();
    assert_eq!(&text[fix.start..fix.end], "😀 @fig-tset");
    let refs = doc.references(&[])?;
    assert_eq!(refs.targets(), std::slice::from_ref(&bib));
    assert_eq!(refs.entries(&bib)?[0].key, "study");
    assert!(refs.entries(&other).is_err());
    let at = text.find("fig-tset").unwrap();
    let doc = || Manuscript::new(root, &file, None, text.to_owned(), at..text.len());
    assert!(
        doc()?
            .references(std::slice::from_ref(&bib))?
            .entries(&bib)
            .is_err()
    );
    let cite = doc()?.references(&[])?.citation(&["study".to_owned()])?;
    assert_eq!(cite.text, "@study");
    assert_eq!(&text[cite.start..cite.end], "@fig-tset");
    assert_eq!(fs::read_to_string(file)?, "old text");
    Ok(())
}

#[test]
fn reviews_are_version_checked_and_never_edit_the_document() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("memo.md");
    let sidecar = dir.path().join("memo.md.vez-review.json");
    fs::write(&file, "😀決定")?;
    let doc = || Manuscript::new(dir.path(), &file, None, "😀決定".to_owned(), 4..10);
    let absent = doc()?.reviews()?;
    assert!(absent.rows.is_empty());
    assert!(!sidecar.exists());
    let source = r#"[{"quote":"決定","at":2,"comment":"校正","replacement":"確認"}]"#;
    fs::write(&sidecar, source)?;
    assert!(doc()?.suggestion(&absent.version, 0).is_err());
    let unverifiable = doc()?.reviews()?;
    assert!(doc()?.suggestion(&unverifiable.version, 0).is_err());

    use sha2::{Digest, Sha256};
    let mut row: serde_json::Value = serde_json::from_str(source)?;
    row[0]["document"] = format!("{:x}", Sha256::digest("😀決定".as_bytes())).into();
    let source = serde_json::to_string(&row)?;
    fs::write(&sidecar, &source)?;
    let notes = doc()?.reviews()?;
    assert_eq!(notes.rows[0].comment, "校正");
    let changed = Manuscript::new(dir.path(), &file, None, "😀決定決定".into(), 4..10)?;
    assert!(changed.suggestion(&notes.version, 0).is_err());
    let edit = doc()?.suggestion(&notes.version, 0)?;
    assert_eq!((edit.start, edit.end, edit.text.as_str()), (4, 10, "確認"));
    assert_eq!(fs::read_to_string(file)?, "😀決定");
    assert_eq!(fs::read_to_string(sidecar)?, source);
    Ok(())
}

#[test]
fn reject_untrusted_paths_and_invalid_ranges() -> Result<()> {
    let root = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    let file = root.path().join("doc.typ");
    let external = outside.path().join("external.typ");
    fs::write(&file, "表")?;
    fs::write(&external, "private")?;
    let open = |p, main, s| Manuscript::new(root.path(), p, main, "表".into(), s);
    assert!(open(&external, None, 0..0).is_err());
    assert!(open(&file, Some(&external), 0..0).is_err());
    assert!(open(&file, None, 0..1).is_err());
    assert!(open(&file, None, 3..4).is_err());
    let outside_bib = r#"#bibliography("../outside.bib")"#;
    let doc = Manuscript::new(root.path(), &file, None, outside_bib.into(), 0..0)?;
    assert!(doc.references(&[]).is_err());
    #[cfg(unix)]
    {
        let link = root.path().join("link.typ");
        std::os::unix::fs::symlink(&external, &link)?;
        assert!(open(&link, None, 0..0).is_err());
        let alias = root.path().join("outside");
        std::os::unix::fs::symlink(outside.path(), &alias)?;
        assert!(
            Manuscript::new(&alias, &alias.join("external.typ"), None, "表".into(), 0..0).is_err()
        );
        let linked_bib = root.path().join("refs.bib");
        std::os::unix::fs::symlink(&external, &linked_bib)?;
        let doc = Manuscript::new(
            root.path(),
            &file,
            None,
            r#"#bibliography("refs.bib")"#.into(),
            0..0,
        )?;
        assert!(doc.references(&[])?.entries(&linked_bib).is_err());
    }
    Ok(())
}
