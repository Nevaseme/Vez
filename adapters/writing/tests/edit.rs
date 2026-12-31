// SPDX-License-Identifier: GPL-3.0-or-later
//! Exercise the public API from a host with no dependencies on Zed or GPUI.
use anyhow::Result;
use vez_writing::table::{Table, TableEdit, from_sheet};

#[test]
fn replacing_a_unicode_selection_and_reopening_its_table_is_one_edit() -> Result<()> {
    let mut doc = String::from("前🙂後");
    let (mut grid, plan) = TableEdit::prepare(&doc, 3..7, true)?.unwrap();
    grid.paste(0, 0, Table::import("試料\t個数\n甲\t3", '\t')?)?;
    grid.header = true;
    let (range, replacement) = plan.replacement(grid.source()?);
    assert_eq!(&doc[range.clone()], "🙂");
    doc.replace_range(range, &replacement);
    assert_eq!(doc, format!("前\n{}\n後", grid.source()?));

    let cursor = doc.find("試料").unwrap();
    let (mut grid, plan) = TableEdit::prepare(&doc, cursor..cursor, false)?.unwrap();
    grid.rows[1][1] = "4".into();
    let (range, replacement) = plan.replacement(grid.source()?);
    doc.replace_range(range, &replacement);
    assert_eq!(doc, format!("前\n{}\n後", grid.source()?));
    assert!(TableEdit::prepare(&doc.replace("試料", "実験"), cursor..cursor, false).is_err());
    Ok(())
}

#[test]
fn invalid_edits_cannot_split_utf8_or_discard_rows() -> Result<()> {
    let text = "あ\n\n後";
    for bad in [
        1..3,
        0..2,
        3..usize::MAX,
        std::ops::Range { start: 4, end: 3 },
    ] {
        assert!(TableEdit::prepare(text, bad, true).is_err());
    }
    assert!(TableEdit::prepare(text, 0..0, false)?.is_none());
    let (_, plan) = TableEdit::prepare(text, 4..4, false)?.unwrap();
    let code = from_sheet("a\tb").unwrap();
    assert_eq!(plan.replacement(code.clone()), (4..4, code));
    let mut grid = Table::new(vec![vec!["original".into()]]);
    let before = grid.source()?;
    assert!(grid.paste(0, 0, vec![]).is_err());
    assert!(
        grid.paste(usize::MAX, 0, vec![vec![String::new()]])
            .is_err()
    );
    assert!(grid.paste(0, 0, vec![vec![String::new()], vec![]]).is_err());
    assert_eq!(grid.source()?, before);
    let mut invalid = Table::new(vec![vec!["1".into(), "2".into()], vec![]]);
    assert!(invalid.move_column(0, 1).is_err());
    assert!(invalid.transpose().is_err());
    assert!(Table::new(vec![]).transpose().is_err());
    Ok(())
}
