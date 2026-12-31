// SPDX-License-Identifier: GPL-3.0-or-later
//! Regression tests for live delta.
use super::*;

#[test]
fn reading_anchor_uses_unique_visible_text_only() {
    let make = |y| Sheet {
        epoch: Arc::new(()),
        index: 3,
        total: 5,
        size: (600., 800.),
        leaves: vec![Leaf {
            at: Entry {
                x: 23.,
                y,
                id: [1; 16],
            },
            text: Some(Arc::new(test_line("月の満ち欠けを観測する"))),
        }],
    };
    let old = make(400.);
    let mut new = make(418.);
    assert_eq!(new.reading_shift(&old, 400., 100.), None);
    new.epoch = old.epoch.clone();
    assert_eq!(new.reading_shift(&old, 400., 100.), Some(18.));
    new.leaves.extend(make(430.).leaves);
    assert_eq!(new.reading_shift(&old, 400., 100.), None);
}
#[test]
fn gaps_and_whitespace_are_not_glyphs() {
    let sheet = Sheet {
        epoch: Arc::new(()),
        index: 0,
        total: 1,
        size: (300., 400.),
        leaves: vec![Leaf {
            at: Entry {
                x: 10.,
                y: 40.,
                id: [2; 16],
            },
            text: Some(Arc::new(test_line("星 空"))),
        }],
    };
    let text = [10., 30., 40., 15.];
    let blank = [20., 80., 40., 20.];
    assert!(sheet.overlaps_text(blank, text));
    assert!(!sheet.overlaps_text(text, text));
    assert!(!sheet.overlaps_text(text, blank));
    for (x, y) in [(9., 37.), (25., 37.), (40., 37.), (11., 44.)] {
        assert!(!sheet.text_at(x, y));
        assert!(sheet.nearby(x, y).words.is_empty());
    }
    assert!(sheet.text_at(30., 37.));
    assert_eq!(sheet.nearby(31., 37.).offset, 2);
}

#[test]
fn cursor_uses_glyph_advances_and_requires_a_unique_match() {
    let hint = Hint::new("反応".chars().rev(), "速度".chars());
    let line = test_line("反応速度");
    assert_eq!(line.offset(&hint), Ok(Some((2, 20.))));
    assert_eq!(test_line("反応速度反応速度").offset(&hint), Err(()));
    assert_eq!(test_line("反応式").offset(&hint), Ok(None));
    let mut ligature = test_line("office");
    ligature.glyphs.pop();
    assert_eq!(
        ligature.offset(&Hint::new("off".chars().rev(), "ice".chars())),
        Ok(None)
    );
}

#[test]
fn snapshots_reject_unknown_and_truncated_packets() {
    let mut store = Store::default();
    let frame = super::super::tests::cursor_frame(1);
    for n in 0..=frame.len() {
        store.apply(&frame[..n]);
        assert!(store.page(0).is_none());
    }
}

#[test]
fn stale_pages_do_not_change_layout_or_starve_the_view() {
    assert!(skip_result(4, 5, 1, 1, true, false));
    assert!(!skip_result(4, 5, 1, 1, true, true));
    assert!(!skip_result(4, 5, 1, 1, false, false));
    assert!(skip_result(4, 5, 0, 1, true, true));
    assert!(skip_result(4, 5, 40, 41, true, true));
    assert!(!skip_result(5, 5, 40, 41, true, false));
}

#[test]
fn only_trusted_glyphs_are_reused() {
    let mut run = test_line("aba");
    run.style = Some([1; 12]);
    let group = r##"<g transform="matrix(1 0 0 -1 38 44.58)"><use xlink:href="#gA" x="0" y="0" fill="#000000" fill-rule="nonzero"/><use xlink:href="#gB" x="10" y="0" fill="#000000" fill-rule="nonzero"/><use xlink:href="#gA" x="20" y="0" fill="#000000" fill-rule="nonzero"/></g>"##;
    let mut dictionary = HashMap::new();
    read_glyphs(group, &run, &mut dictionary).unwrap();
    assert_eq!(write_group(group, &run, &dictionary).unwrap(), group);
    let joined = joined_run("afia").unwrap();
    let mut joined_ids = Dictionary::from([(1, "gA"), (2, "gB")]);
    assert!(read_glyphs(group, &joined, &mut joined_ids).is_none());
    assert!(write_group(group, &joined, &joined_ids).is_none());
    assert!(write_group(group, &test_line("abc"), &dictionary).is_none());
    assert!(
        read_glyphs(
            &group.replace("x=\"10\"", "x=\"12\""),
            &run,
            &mut HashMap::new()
        )
        .is_none()
    );
    assert!(
        read_glyphs(
            &group.replace("#000000", "#123456"),
            &run,
            &mut HashMap::new()
        )
        .is_none()
    );
    assert!(
        read_glyphs(
            &group.replace("#gB", "#gA\" onload=\"evil"),
            &run,
            &mut HashMap::new()
        )
        .is_none()
    );
}

#[test]
fn a_new_session_cannot_reuse_old_items() {
    let mut store = Store::default();
    let line = Arc::new(test_line("研究結果は星空写真"));
    let id = [7; 16];
    store.entries.insert(id, Node::Text(line));
    store.apply(&super::super::tests::cursor_frame(7));
    let page = store.page(0).unwrap();
    let hint = Hint::new("研究".chars().rev(), "結果は星空写真".chars());
    let (pos, anchor) = page.locate((0, 0., 0.), &hint, 2).unwrap();
    assert_eq!(pos, (0, 20., 0.));
    let next = Hint::new("研究結".chars().rev(), "果は星空写真".chars());
    assert_eq!(anchor.moved(&next, 3), Some((0, 30., 0.)));
    assert_eq!(anchor.moved(&next, 4), None);
    assert!(page.locate((1, 0., 0.), &hint, 2).is_none());
    assert!(page.locate((0, 0., 16.), &hint, 2).is_none());
    let mut frame = super::super::tests::cursor_frame(7);
    frame.splice(..8, b"new,".iter().copied());
    store.apply(&frame);
    assert!(store.page(0).is_none());
    assert!(!Arc::ptr_eq(&store.epoch, &page.epoch));
}

#[test]
fn unrelated_files_back_off_only_while_lookups_go_unanswered() {
    let mut probes = Probes::default();
    let now = std::time::Instant::now();
    let later = |ms| now + std::time::Duration::from_millis(ms);
    probes.sent(now, false);
    assert!(!probes.wait(later(180)));
    probes.sent(later(190), true);
    assert!(probes.wait(later(200)));
    probes.reply();
    assert!(!probes.wait(later(240)));
    probes.sent(later(250), true);
    probes.sent(later(480), true);
    assert!(probes.wait(later(490)));
    assert!(!probes.wait(later(1700)));
    probes.sent(later(1800), false);
    assert!(!probes.wait(later(1820)));
}
#[test]
fn markers_and_the_caret_after_a_heading_resolve_to_visible_glyphs() {
    let target = |s: &str, col: usize| {
        let chars: Vec<_> = s.chars().collect();
        Hint::clicked(
            col as u32,
            chars[..col].iter().rev().copied(),
            chars[col..].iter().copied(),
        )
    };
    for col in 0..=3 {
        assert_eq!(target("== 【評価】", col).0, 3);
    }
    assert_eq!(target("== 【評価】", 7).0, 6);
    assert_eq!(target("== 【評価】   ", 9).0, 6);
    assert_eq!(target("=== 😀β", 6).0, 5);
    assert_eq!(target("a == b", 6).0, 6);
    assert_eq!(target("== ", 2).0, 2);
    let s = "  \"値|−1.23|4.56\",";
    let (_, hint) = target(s, s.chars().count() - 1);
    let cell = hint.cell().unwrap();
    assert_eq!(
        (cell.text.as_str(), cell.before.as_str()),
        ("4.56", "−1.23")
    );
}
#[test]
fn absolute_values_and_plain_text_keep_normal_cursor_sync() {
    assert!(
        Hint::new("$ a |x".chars().rev(), "| b $".chars())
            .cell()
            .is_none()
    );
    assert!(
        Hint::new("\"a\nA|".chars().rev(), "X|B\n\"".chars())
            .cell()
            .is_none()
    );
    let left = "\"one|two|three|four|光";
    let right = "量|five|six|seven|eight\"";
    assert_eq!(
        Hint::new(left.chars().rev(), right.chars())
            .cell()
            .unwrap()
            .text,
        "光量"
    );
}

#[test]
fn table_glyphs_map_both_ways_and_repeated_rows_are_ambiguous() {
    let mut sheet = Sheet {
        epoch: Arc::new(()),
        index: 1,
        total: 2,
        size: (160., 100.),
        leaves: vec![],
    };
    for (y, label) in [(20., "実測"), (29., "予測")] {
        for (x, text) in [(10., label), (50., "0.428")] {
            sheet.leaves.push(Leaf {
                at: Entry { x, y, id: [0; 16] },
                text: Some(Arc::new(test_line(text))),
            });
        }
    }
    let hit = sheet.nearby(71., 23.);
    assert_eq!(hit.words[0], "0.428");
    assert_eq!(hit.offset, 2);
    assert!(sheet.nearby(110., 40.).words.is_empty());
    let h = Hint::new("\"予測|0.".chars().rev(), "428\"".chars());
    let cell = h.cell().unwrap();
    assert_eq!(sheet.locate_cell(&cell), Some((1, 70., 29.)));
    assert_eq!(Sheet::unique_cell([&sheet, &sheet], &cell), None);
    sheet.leaves[0].text = Some(Arc::new(test_line("予測")));
    assert_eq!(sheet.locate_cell(&cell), None);
    assert!(Hint::new("予測".chars(), "値".chars()).cell().is_none());
}

#[test]
fn japanese_runs_share_a_baseline_but_columns_do_not() {
    let mut sheet = Sheet {
        epoch: Arc::new(()),
        index: 0,
        total: 1,
        size: (100., 120.),
        leaves: Vec::new(),
    };
    for (x, text) in [(10., "研究結果"), (50., "は"), (60., "星空写真")] {
        sheet.leaves.push(Leaf {
            at: Entry {
                x,
                y: 20.,
                id: [1; 16],
            },
            text: Some(Arc::new(test_line(text))),
        });
    }
    let h = Hint::new("研究結果は星".chars().rev(), "空写真".chars());
    assert_eq!(sheet.locate((0, 10., 20.), &h, 6).unwrap().0, (0, 70., 20.));
    sheet.leaves[2].at.x += 8.;
    assert!(sheet.locate((0, 10., 20.), &h, 6).is_none());
}
#[test]
fn unmatched_source_never_confirms_a_marker_at_the_reported_origin() {
    let sheet = Sheet {
        epoch: Arc::new(()),
        index: 0,
        total: 1,
        size: (200., 300.),
        leaves: vec![Leaf {
            at: Entry {
                x: 10.,
                y: 20.,
                id: [0; 16],
            },
            text: Some(Arc::new(test_line("異なる文字列"))),
        }],
    };
    for s in [
        "長い文章が入る。",
        "短",
        "x",
        "#strong[赤]",
        "手順1.2を示す。",
    ] {
        let hint = Hint::new("".chars(), s.chars());
        assert!(sheet.locate((0, 10., 20.), &hint, 0).is_none());
    }
}

#[test]
fn a_soft_wrap_belongs_to_the_next_printed_character() {
    let before = "今日の観測を終えた。";
    let after = "明日の記録を準備する。";
    let sheet = Sheet {
        epoch: Arc::new(()),
        index: 2,
        total: 4,
        size: (300., 400.),
        leaves: [
            (20., 20., before),
            (10., 34., "明"),
            (20., 34., "日の記録を準備する。"),
        ]
        .into_iter()
        .map(|(x, y, text)| Leaf {
            at: Entry { x, y, id: [1; 16] },
            text: Some(Arc::new(test_line(text))),
        })
        .collect(),
    };
    let origin = (2, 20., 20.);
    let column = before.chars().count() as u32;
    let hint = Hint::new(before.chars().rev(), after.chars());
    let target = (2, 10., 34.);
    assert_eq!(sheet.locate(origin, &hint, column).unwrap().0, target);
    let start = Hint::new("".chars(), before.chars().chain(after.chars()));
    let (_, span) = sheet.locate(origin, &start, 0).unwrap();
    assert_eq!(span.moved(&hint, column), Some(target));
    let (_, anchor) = sheet.match_line(origin, &start, 0, false).unwrap().unwrap();
    assert_eq!(anchor.moved(&hint, column), None);
    let end = Hint::new(before.chars().rev(), "\n".chars());
    assert_eq!(anchor.moved(&end, column), Some((2, 120., 20.)));
}

#[test]
fn wrapped_japanese_caret_uses_unique_context_not_the_first_span() {
    let mut sheet = Sheet {
        epoch: Arc::new(()),
        index: 6,
        total: 8,
        size: (600., 800.),
        leaves: vec![],
    };
    for (y, s) in [
        (20., "進捗率 42.50 %"),
        (55., "夜間に観測した星を翌日の星図に記録しておきます。"),
    ] {
        sheet.leaves.push(Leaf {
            at: Entry {
                x: 10.,
                y,
                id: [1; 16],
            },
            text: Some(Arc::new(test_line(s))),
        });
    }
    let left = "夜間に観測した星を翌日の星図に記録して";
    let h = Hint::new(left.chars().rev(), "おきます。".chars());
    let result = sheet.locate((6, 10., 20.), &h, 170).unwrap();
    assert_eq!(result.0, (6, 10. + left.chars().count() as f32 * 10., 55.));
    let copy = sheet.leaves[1].text.clone();
    sheet.leaves.push(Leaf {
        at: Entry {
            x: 10.,
            y: 85.,
            id: [1; 16],
        },
        text: copy,
    });
    assert!(sheet.locate((6, 10., 20.), &h, 170).is_none());
    assert!(sheet.resolve((6, 10., 20.), &h, 170).is_err());
}
#[test]
fn invalid_references_and_cycles_do_not_expand() {
    let data = [0xff; 32];
    let body = Body(&data);
    assert!(body.back(0, 8, 32).is_none());
    assert!(body.array(0, 48, 32, MAX_NODES).is_none());
    let mut store = Store::default();
    let item = Entry {
        x: 0.,
        y: 0.,
        id: [9; 16],
    };
    store
        .entries
        .insert(item.id, Node::Group(vec![item.clone()]));
    store.apply(&super::super::tests::cursor_frame(9));
    assert!(store.page(0).is_none());
}

#[test]
fn socket_updates_match_exported_pixels_and_reject_reflow() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let svg = |id| {
        STANDARD.encode(format!(r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100pt" height="120pt" viewBox="0 0 100 120"><g transform="matrix(1 0 0 -1 12 20)"><use xlink:href="#gA" x="0" y="0" fill="#000000" fill-rule="nonzero"/><use xlink:href="#gB" x="10" y="0" fill="#000000" fill-rule="nonzero"/><use xlink:href="#g{id}" x="20" y="0" fill="#000000" fill-rule="nonzero"/></g><defs><symbol id="gA" overflow="visible"><path d="M0 0h5v8h-5Z"/></symbol><symbol id="gB" overflow="visible"><path d="M0 0h8v6h-8Z"/></symbol></defs></svg>"##))
    };
    let epoch = Arc::new(());
    let sheet = |text, id, x| {
        let mut run = test_line(text);
        run.style = Some([1; 12]);
        Arc::new(Sheet {
            epoch: epoch.clone(),
            index: 0,
            total: 1,
            size: (100., 120.),
            leaves: vec![Leaf {
                at: Entry {
                    id: [id; 16],
                    x,
                    y: 20.,
                },
                text: Some(Arc::new(run)),
            }],
        })
    };
    let mut base = super::super::rasterize(&svg('A'), 200, None).unwrap();
    let previous = base.scene.as_mut().unwrap();
    previous.sheet = Some(sheet("aba", 1, 12.));
    let mut result = sheet("abb", 2, 12.).patch(previous, 200).unwrap();
    let expected = super::super::rasterize(&svg('B'), 200, None).unwrap();
    assert!(result.scene.as_ref().unwrap().provisional);
    assert!(sheet("abb", 2, 13.).patch(previous, 200).is_none());
    assert!(sheet("abc", 3, 12.).patch(previous, 200).is_none());
    let previous = super::super::Strip {
        rows: 0..base.height as usize,
        image: base.bgra,
    };
    let rows = result
        .strips(&[previous], |s| Some(s.as_slice()), |_, _, data| Ok(data))
        .unwrap();
    assert!(rows.into_iter().flat_map(|r| r.image).eq(expected.bgra));
}

#[test]
fn split_japanese_runs_can_reflow_with_known_ink() {
    let epoch = Arc::new(());
    let make = |runs: &[(&str, u8, f32, f32)]| {
        Arc::new(Sheet {
            epoch: epoch.clone(),
            index: 0,
            total: 1,
            size: (100., 120.),
            leaves: runs
                .iter()
                .map(|&(text, id, x, y)| {
                    let mut run = test_line(text);
                    run.style = Some([1; 12]);
                    Leaf {
                        at: Entry { id: [id; 16], x, y },
                        text: Some(Arc::new(run)),
                    }
                })
                .collect(),
        })
    };
    let old = make(&[("日本", 1, 12., 20.), ("語", 2, 32., 20.)]);
    let new = make(&[
        ("日本語", 3, 12., 20.),
        ("日", 4, 12., 34.),
        ("本", 5, 22., 34.),
    ]);
    let ids = Dictionary::from([
        ('日' as u32, "gA"),
        ('本' as u32, "gB"),
        ('語' as u32, "gC"),
    ]);
    let group = |leaf: &Leaf| {
        write_group(
            &format!("{TRANSFORM}{} {})\">", leaf.at.x, leaf.at.y),
            leaf.text.as_ref().unwrap(),
            &ids,
        )
        .unwrap()
    };
    let source = PageSource {
        header: String::new(),
        unit_viewbox: true,
        parts: old.leaves.iter().map(|l| group(l).into()).collect(),
        glyphs: Default::default(),
    };
    let changed = new
        .replace_line(&old, &source)
        .expect("reflow of verified text");
    let expected: Vec<Arc<str>> = new.leaves.iter().map(|l| group(l).into()).collect();
    assert_eq!(changed.parts, expected);
    assert!(
        make(&[("日本語", 3, 12., 20.), ("未知", 6, 12., 34.)])
            .replace_line(&old, &source)
            .is_none()
    );
    let mut broken = source.clone();
    broken.parts.insert(1, Arc::from("<path/>"));
    assert!(new.replace_line(&old, &broken).is_none());
}

fn word(b: &mut [u8], i: usize, n: i32) {
    b[i..i + 4].copy_from_slice(&n.to_le_bytes())
}
fn array(b: &mut [u8], i: usize, p: i32, n: i32) {
    word(b, i, p - i as i32);
    word(b, i + 4, n)
}

fn text_body() -> Vec<u8> {
    // A minimal group containing one translated LTR text item.
    let mut body = vec![0u8; 256];
    body[..11].copy_from_slice(b"ltr\0#000aba");
    for (i, id) in [1, 2, 1].into_iter().enumerate() {
        word(&mut body, 20 + i * 20, 10f32.to_bits() as i32);
        word(&mut body, 28 + i * 20, id);
    }
    array(&mut body, 76, 4, 4);
    array(&mut body, 92, 0, 3);
    array(&mut body, 100, 72, 1);
    word(&mut body, 108, 10f32.to_bits() as i32);
    array(&mut body, 112, 8, 3);
    array(&mut body, 120, 12, 3);
    word(&mut body, 128, 12f32.to_bits() as i32);
    word(&mut body, 132, 20f32.to_bits() as i32);
    body[136..168].fill(2);
    body[168] = 4;
    word(&mut body, 172, 84 - 172);
    word(&mut body, 176, 112 - 176);
    body[200..216].fill(7);
    body[216] = 6;
    array(&mut body, 220, 128, 1);
    let empty = super::super::tests::cursor_frame(7);
    body.extend_from_slice(&empty[40..]);
    let trailer = body.len() - 36;
    array(&mut body, trailer, 152, 2);
    body
}

// Three physical glyphs, with a potentially joined middle glyph.
fn joined_run(text: &str) -> Option<Run> {
    let mut body = text.as_bytes().to_vec();
    let base = body.len();
    body.extend(text_body());
    array(&mut body, base + 112, 0, base as i32);
    word(&mut body, base + 40, 13.5f32.to_bits() as i32);
    Body(&body).text(base + 172, base + 152)
}

#[test]
fn joined_letters_share_one_real_position_without_shifting_other_words() {
    for cluster in ["ff", "fi", "fl", "ffi", "ffl"] {
        let text = format!("a{cluster}a");
        let run = joined_run(&text).unwrap();
        assert_eq!(run.end, 33.5);
        assert!(!run.aligned);
        let sheet = Sheet {
            epoch: Arc::new(()),
            index: 0,
            total: 1,
            size: (100., 100.),
            leaves: vec![Leaf {
                at: Entry {
                    x: 10.,
                    y: 20.,
                    id: [1; 16],
                },
                text: Some(Arc::new(run)),
            }],
        };
        let hint = |i| Hint::new(text[..i].chars().rev(), text[i..].chars());
        let origin = (0, 10., 20.);
        let (_, anchor) = sheet.locate(origin, &hint(0), 0).unwrap();
        let xs = std::iter::once(10.)
            .chain(std::iter::repeat_n(20., cluster.len()))
            .chain([33.5, 43.5]);
        for (i, x) in xs.enumerate() {
            let expected = (0, x, 20.);
            let hit = sheet.locate(origin, &hint(i), i as u32).unwrap();
            assert_eq!(hit.0, expected);
            assert_eq!(anchor.moved(&hint(i), i as u32), Some(expected));
        }
        assert_eq!(sheet.nearby(27., 17.).offset, 1);
        assert_eq!(sheet.nearby(35., 17.).offset, text.len() - 1);
    }
}

#[test]
fn ambiguous_or_inconsistent_clusters_do_not_create_coordinates() {
    assert!(joined_run("aba").unwrap().aligned);
    assert!(joined_run("fif").unwrap().aligned);
    for text in [
        "abcd",
        "afib",
        "fifi",
        "afifa",
        "afffa",
        "a\u{301}ba",
        "a\u{200d}ba",
    ] {
        assert!(joined_run(text).is_none(), "{text:?}");
    }
}

// Put the translated group on page three, outside the initial window.
fn middle_frame(body: &[u8]) -> Vec<u8> {
    let pages = body.len() - 132 - 24;
    let mut frame = b"new,".to_vec();
    frame.extend_from_slice(&body[..pages]);
    for index in 0..5 {
        frame.extend([if index == 2 { 7 } else { 2 }; 16]);
        frame.extend_from_slice(&body[pages + 16..pages + 24]);
    }
    let tail = frame.len();
    frame.extend_from_slice(&body[pages + 24..]);
    word(&mut frame, tail + 8, -128);
    word(&mut frame, tail + 12, 5);
    word(&mut frame, tail + 32, -160);
    for field in [tail + 60, tail + 96] {
        let offset = i32::from_le_bytes(Body(&frame).bytes(field).unwrap());
        word(&mut frame, field, offset - 4 * 24);
    }
    frame
}

#[test]
fn figures_do_not_displace_middle_page_cursor_positions() {
    let mut store = Store::default();
    let frame = middle_frame(&text_body());
    store.apply(&frame);
    let bytes = store.bytes;

    // Opaque payload before the referenced arrays leaves their relative
    // offsets unchanged, as when an illustrated report embeds a bitmap.
    let mut illustrated = b"new,".to_vec();
    illustrated.resize(4 + MAX_BYTES + 8, 0);
    illustrated.extend_from_slice(&frame[4..]);
    store.apply(&illustrated);
    let middle = store.page(2).expect("middle page lost its text index");
    let hint = Hint::new("ab".chars().rev(), "a".chars());
    assert_eq!(
        middle.locate((2, 12., 20.), &hint, 2).unwrap().0,
        (2, 32., 20.)
    );
    assert_eq!(store.bytes, bytes);
}

#[test]
fn wire_text_survives_an_empty_delta_and_invalid_offsets_fall_back() {
    let body = text_body();
    let empty = super::super::tests::cursor_frame(7);
    let trailer = body.len() - 36;
    let frame = [b"new,".as_slice(), &body].concat();
    let mut fractional = body.clone();
    for (i, advance) in [7.0703125f32, 2.680664, 5.678711].into_iter().enumerate() {
        word(&mut fractional, 20 + i * 20, advance.to_bits() as i32);
    }
    let row = Body(&fractional).text(172, 152).unwrap();
    assert!(row.aligned);
    assert_eq!(row.glyphs[2].x, 9.750977);
    word(&mut fractional, 40, 2.68123f32.to_bits() as i32);
    assert!(!Body(&fractional).text(172, 152).unwrap().aligned);
    // A space discarded by line wrapping has zero advance. Preserve the
    // rest of the run without accepting zero-width ink or internal gaps.
    let mut wrapped = body.clone();
    word(&mut wrapped, 60, 0);
    assert!(Body(&wrapped).text(172, 152).is_none());
    wrapped[10] = b' ';
    let row = Body(&wrapped).text(172, 152).unwrap();
    assert_eq!(row.end, 20.);
    word(&mut wrapped, 40, 0);
    wrapped[9] = b' ';
    assert!(Body(&wrapped).text(172, 152).is_none());
    let mut store = Store::default();
    store.apply(&frame);
    let before = store.page(0).unwrap();
    store.apply(&empty);
    assert!(
        Arc::ptr_eq(&before, &store.page(0).unwrap()),
        "cursor lookup must not flatten the page again"
    );
    let hint = Hint::new("ab".chars().rev(), "a".chars());
    let page = store.page(0).unwrap();
    assert_eq!(
        page.locate((0, 12., 20.), &hint, 2).unwrap().0,
        (0, 32., 20.)
    );
    for field in [220, 224, trailer, trailer + 4] {
        let mut invalid = frame.clone();
        word(&mut invalid, field + 4, i32::MAX);
        store.apply(&invalid);
        assert!(store.page(0).is_none());
        store.apply(&frame);
        assert!(store.page(0).is_some());
    }
}

fn oversized_body() -> Vec<u8> {
    let mut large = text_body();
    let entries = large.split_off(152);
    let extra = 81;
    let refs = 2048;
    large.resize(152 + refs * 24, 0);
    let start = large.len();
    large.extend_from_slice(&entries[..96]);
    word(&mut large, start + 20, 84 - (start + 20) as i32);
    word(&mut large, start + 24, 112 - (start + 24) as i32);
    array(&mut large, start + 68, 128, 1);
    for id in 0..extra {
        let p = large.len();
        large.resize(p + 48, 0);
        large[p..p + 16].fill(10 + id);
        large[p + 16] = 6;
        array(&mut large, p + 20, 152, refs as i32);
    }
    large.extend_from_slice(&entries[96..]);
    let t = large.len() - 36;
    array(&mut large, t, start as i32, 2 + extra as i32);
    large
}

#[test]
fn more_wire_records_than_cached_nodes_still_allow_a_focused_page() {
    let mut body = text_body();
    let tail = body.split_off(152 + 2 * 48);
    for i in 0..MAX_NODES {
        let start = body.len();
        body.resize(start + 48, 0);
        word(&mut body, start, i as i32);
    }
    body.extend(tail);
    let vectors = body.len() - 36;
    array(&mut body, vectors, 152, (MAX_NODES + 2) as i32);
    let mut store = Store {
        focus: 2,
        ..Store::default()
    };
    store.apply(&middle_frame(&body));
    assert!(store.page(2).is_some());
    assert_eq!(store.entries.len(), 2);

    word(&mut body, 152 + 2 * 48, 1); // duplicate ID
    store.apply(&middle_frame(&body));
    assert!(store.page(2).is_none());
    word(&mut body, vectors + 4, (MAX_WIRE_NODES + 1) as i32);
    store.apply(&middle_frame(&body));
    assert!(store.page(2).is_none());
}

#[test]
fn sparse_jump_waits_for_the_latest_point_on_the_same_layout() {
    let mut store = Store::default();
    let large = oversized_body();
    store.apply(&[b"new,".as_slice(), &large].concat());
    assert!(
        store.page(0).is_some(),
        "off-screen vectors exhausted the budget"
    );
    assert!(store.bytes <= MAX_BYTES);

    let frame = middle_frame(&large);
    store.apply(&frame);
    assert!(store.sparse && store.page(2).is_none());
    let now = std::time::Instant::now();
    let first = (2, 12., 20.);
    let latest = (2, 22., 20.);
    assert!(matches!(store.jump(Some(first), now), Jump::Request));
    assert!(matches!(store.jump(Some(latest), now), Jump::Pending));
    let empty = middle_frame(&super::super::tests::cursor_frame(7)[8..]);
    assert!(store.apply(&[b"diff-v1,".as_slice(), &empty[4..]].concat()));
    assert_eq!(store.resume_jump(&frame), Some(latest));
    store.apply(&frame);
    assert!(matches!(
        store.jump(Some(latest), now),
        Jump::Ready(Some(_))
    ));
    assert!(store.bytes <= MAX_BYTES);

    store.focus = 0;
    store.apply(&frame);
    assert!(matches!(store.jump(Some(first), now), Jump::Request));
    assert!(matches!(
        store.jump(Some((0, 0., 0.)), now),
        Jump::Ready(Some(_))
    ));
    assert_eq!(store.resume_jump(&frame), None);
    store.jump(Some(first), now);
    let mut edited = frame.clone();
    let page = edited.len() - 132 - 3 * 24;
    edited[page] ^= 1;
    assert_eq!(store.resume_jump(&edited), None);
    store.apply(&[b"diff-v1,".as_slice(), &edited[4..]].concat());
    assert_eq!(store.resume_jump(&frame), None);
}

#[test]
fn repeated_ids_cannot_expand_an_unbounded_page() {
    let mut store = Store::default();
    let text = Entry {
        x: 0.,
        y: 0.,
        id: [1; 16],
    };
    store
        .entries
        .insert(text.id, Node::Text(Arc::new(test_line(&"x".repeat(4096)))));
    store.entries.insert([2; 16], Node::Group(vec![text; 100]));
    store.apply(&super::super::tests::cursor_frame(2));
    assert!(store.page(0).is_none());
}

#[test]
fn offscreen_cell_jump_preserves_the_visible_page_and_rejects_duplicates() {
    let mut store = Store::default();
    store.entries.insert([0; 16], Node::Other);
    for (id, text) in [(1, "sample"), (2, "4.56")] {
        store
            .entries
            .insert([id; 16], Node::Text(Arc::new(test_line(text))));
    }
    store.entries.insert(
        [3; 16],
        Node::Group(vec![
            Entry {
                x: 10.,
                y: 50.,
                id: [1; 16],
            },
            Entry {
                x: 95.,
                y: 50.,
                id: [2; 16],
            },
        ]),
    );
    for page in 0..6 {
        let records = &mut store.history.pages;
        records.extend_from_slice(&[if page == 5 { 3 } else { 0 }; 16]);
        records.extend_from_slice(&400f32.to_le_bytes());
        records.extend_from_slice(&300f32.to_le_bytes());
    }
    let current = store.page(0).unwrap();
    let quoted = "\"sample|4.56\"";
    let (_, hint) = Hint::clicked(quoted.len() as u32, quoted.chars().rev(), [].into_iter());
    let cell = hint.cell().unwrap();
    assert_eq!(store.find_cell(&cell).unwrap().0, 5);
    assert!(Arc::ptr_eq(&current, &store.page(0).unwrap()));
    store.history.pages[24..40].fill(3);
    assert_eq!(store.find_cell(&cell), None);
    assert!(Arc::ptr_eq(&current, &store.page(0).unwrap()));
}

#[test]
fn table_cells_require_complete_matching_columns() {
    let mut sheet = Sheet {
        epoch: Arc::new(()),
        index: 0,
        total: 1,
        size: (400., 300.),
        leaves: vec![],
    };
    for (x, text) in [(10., "第十一班"), (110., "1.50"), (200., "北側")] {
        sheet.leaves.push(Leaf {
            at: Entry {
                x,
                y: 32.,
                id: [0; 16],
            },
            text: Some(Arc::new(test_line(text))),
        });
    }
    let at = |a: &str, b: &str| {
        let hint = Hint::new(a.chars().rev(), b.chars());
        hint.cell().and_then(|h| sheet.locate_cell(&h))
    };
    assert_eq!(at("\"一班|1.", "50|北\""), None);
    assert_eq!(at("\"第十一班|1.", "50|南側\""), None);
    assert_eq!(at("\"第十一班 | 1.", "50 | 北側\""), Some((0, 130., 32.)));
}

#[test]
fn long_mixed_text_keeps_click_context_and_glyph_offset() {
    let text = "夜空に輝く星の観測記録。".repeat(10);
    let run = test_line(&text);
    let sheet = Sheet {
        epoch: Arc::new(()),
        index: 0,
        total: 1,
        size: (1500., 600.),
        leaves: vec![Leaf {
            at: Entry {
                x: 10.,
                y: 40.,
                id: [0; 16],
            },
            text: Some(Arc::new(run)),
        }],
    };
    let hit = sheet.nearby(712., 37.);
    let word = hit.words.first().expect("long run");
    assert!(word.chars().count() <= 64);
    assert_eq!(word.chars().nth(hit.offset), text.chars().nth(70));
}

#[test]
fn repeated_plain_lines_use_the_source_offset_or_decline_ambiguous_matches() {
    let line = "カメラの露出を少しずつ変えて写真に残す。";
    let width = line.chars().count();
    let mut sheet = Sheet {
        epoch: Arc::new(()),
        index: 0,
        total: 1,
        size: (300., 400.),
        leaves: Vec::new(),
    };
    let origin = (0, 10., 20.);
    for row in 0..8 {
        let y = 20. + row as f32 * 14.;
        sheet.leaves.push(Leaf {
            at: Entry {
                x: 10.,
                y,
                id: [0; 16],
            },
            text: Some(Arc::new(test_line(line))),
        });
        let src = line.repeat(row + 1);
        let col = row * width + 5;
        let (l, r) = src.split_at(src.char_indices().nth(col).unwrap().0);
        let hint = Hint::new(l.chars().rev(), r.chars());
        let point = sheet.locate(origin, &hint, col as u32).map(|h| h.0);
        if col < Hint::WINDOW {
            assert_eq!(point, Some((0, 60., y)), "row {row}");
        } else {
            assert!(point.is_none() || point == Some((0, 60., y)), "row {row}");
        }
    }
}

#[test]
fn decoration_and_wrap_preserve_source_positions() {
    let mut sheet = Sheet {
        epoch: Arc::new(()),
        index: 0,
        total: 1,
        size: (200., 300.),
        leaves: vec![],
    };
    for (x, y, text) in [
        (40., 10., Some("空")),
        (40., 11., None),
        (50., 10., Some("の色")),
        (20., 3., None),
        (10., 24., Some("です")),
    ] {
        sheet.leaves.push(Leaf {
            at: Entry { x, y, id: [0; 16] },
            text: text.map(|s| Arc::new(test_line(s))),
        });
    }
    let s = "#underline[空の色です]";
    let start = "#underline[".len();
    let hint = |i| {
        let (l, r) = s.split_at(s.char_indices().nth(start + i).unwrap().0);
        Hint::new(l.chars().rev(), r.chars())
    };
    let at = |i| sheet.locate((0, 40., 10.), &hint(i), (start + i) as u32);
    let (_, anchor) = at(0).unwrap();
    for (i, (x, y)) in [(40., 10.), (50., 10.), (60., 10.), (10., 24.), (20., 24.)]
        .into_iter()
        .enumerate()
    {
        assert_eq!(at(i).unwrap().0, (0, x, y));
        assert_eq!(anchor.moved(&hint(i), (start + i) as u32), Some((0, x, y)));
    }
    sheet.leaves[2].at.x += 20.;
    assert!(
        sheet
            .locate((0, 40., 10.), &hint(1), (start + 1) as u32)
            .is_none()
    );
}

#[test]
fn markup_does_not_move_the_cursor_to_the_span_origin() {
    let prefix = "観測中に見つけた星を記録。";
    let suffix = "について調べる。";
    for (open, word, close) in [
        ("#strong[", "冬の星空", "]"),
        ("#text(fill: red)[", "光", "]"),
        ("#box[#emph[", "遠い星", "]]"),
        ("#emph[", "🌙が昇る", "]"),
        ("#link(\"https://example.com\")[", "地図", "]"),
        ("*", "説明文", "*"),
        ("#underline[", "観測中に見つけた星を記録。", "]"),
    ] {
        let src = format!("{prefix}{open}{word}{close}{suffix}");
        let mut sheet = Sheet {
            epoch: Arc::new(()),
            index: 0,
            total: 1,
            size: (500., 300.),
            leaves: vec![],
        };
        let mut x = 10.;
        let mut from = 0;
        let mut cases = Vec::new();
        for (s, gap) in [(prefix, open), (word, close), (suffix, "")] {
            let run = test_line(s);
            cases.push((from, x, s));
            from += s.len() + gap.len();
            let end = x + run.end;
            sheet.leaves.push(Leaf {
                at: Entry {
                    x,
                    y: 20.,
                    id: [0; 16],
                },
                text: Some(Arc::new(run)),
            });
            x = end;
        }
        for (from, x, s) in cases {
            for (i, (at, _)) in s.char_indices().enumerate() {
                let (l, r) = src.split_at(from + at);
                let h = Hint::new(l.chars().rev(), r.chars());
                let hit = sheet.locate((0, x, 20.), &h, l.chars().count() as u32);
                assert_eq!(
                    hit.map(|h| h.0),
                    Some((0, x + i as f32 * 10., 20.)),
                    "{l}|{r}"
                );
            }
        }
    }
}

#[test]
fn inline_math_cannot_displace_adjacent_prose() {
    // Tinymist reports one span origin. A formula can touch the last
    // glyph of a sentence and share its baseline, even across fonts.
    let before = "観測図1.2の星の明るさを記録する。";
    let after = "次に望遠鏡を調整した。";
    let formula = "$k=2$";
    let source = format!("{before}{formula}{after}");
    let start = 15.;
    let n = before.chars().count();
    let mut sheet = Sheet {
        epoch: Arc::new(()),
        index: 2,
        total: 3,
        size: (500., 300.),
        leaves: Vec::new(),
    };
    for (x, y, text) in [
        (start, 30., before),
        (start + n as f32 * 10., 30., "𝑘"),
        (start, 44., "2"),
        (start + 10., 44., after),
    ] {
        sheet.leaves.push(Leaf {
            at: Entry { x, y, id: [1; 16] },
            text: Some(Arc::new(test_line(text))),
        });
    }
    for (first, len, origin) in [
        (0, n, (2, start, 30.)),
        (
            n + formula.len(),
            after.chars().count(),
            (2, start + 10., 44.),
        ),
    ] {
        let mut cached: Option<Anchor> = None;
        for i in 0..len {
            let col = first + i;
            let byte = source.char_indices().nth(col).unwrap().0;
            let hint = Hint::new(source[..byte].chars().rev(), source[byte..].chars());
            let expected = (2, origin.1 + i as f32 * 10., origin.2);
            let hit = sheet.locate(origin, &hint, col as u32);
            assert_eq!(hit.as_ref().map(|v| v.0), Some(expected), "column {col}");
            if let Some(anchor) = &cached {
                assert_eq!(anchor.moved(&hint, col as u32), Some(expected));
            }
            cached = hit.map(|v| v.1);
        }
    }
}

#[test]
fn cursor_after_math_uses_glyph_positions_past_the_leading_space() {
    let mut page = Sheet {
        epoch: Arc::new(()),
        index: 39,
        total: 40,
        size: (600., 800.),
        leaves: vec![Leaf {
            at: Entry {
                x: 103.,
                y: 80.,
                id: [0; 16],
            },
            text: Some(Arc::new(test_line("North"))),
        }],
    };
    let prefix = "星空🌠の観測 $x^2 + y^2$ ";
    for i in 0..=5 {
        let s = format!("{prefix}{}", &"North"[..i]);
        let hint = Hint::new(s.chars().rev(), "North"[i..].chars());
        let (p, _) = page
            .locate((39, 100., 80.), &hint, s.chars().count() as u32)
            .unwrap();
        assert_eq!(p, (39, 103. + i as f32 * 10., 80.));
    }
    page.leaves[0].at.x = 115.;
    let h = Hint::new(prefix.chars().rev(), "North".chars());
    assert!(page.locate((39, 100., 80.), &h, 19).is_none());
}

fn cover_hint(marked: &str) -> Option<CoverHint> {
    let (left, right) = marked.split_once('^')?;
    let source = format!("{left}{right}");
    let start = left.rfind('\n').map_or(0, |i| i + 1);
    CoverHint::new(left.len(), start, |i| source[i..].chars())
}

#[test]
fn cover_strings_resolve_offscreen_with_split_runs_and_repeated_dates() {
    let mut store = Store::default();
    let mut entries = Vec::new();
    for (x, y, text) in [
        (10., 50., "表紙"),
        (30., 50., "の"),
        (40., 50., "題名"),
        (10., 90., "2031"),
        (60., 90., "年"),
        (80., 90., "04"),
        (110., 90., "月"),
        (130., 90., "07"),
        (160., 90., "日"),
        (10., 140., "2031"),
        (60., 140., "年"),
        (80., 140., "04"),
        (110., 140., "月"),
        (130., 140., "25"),
        (160., 140., "日"),
        (10., 180., "A"),
        (80., 180., "7"),
        (130., 180., "7007"),
        (10., 220., "所属：資料編集部"),
    ] {
        let id = [entries.len() as u8 + 1; 16];
        store
            .entries
            .insert(id, Node::Text(Arc::new(test_line(text))));
        entries.push(Entry { x, y, id });
    }
    store.entries.insert([100; 16], Node::Group(entries));
    store.entries.insert([101; 16], Node::Other);
    for page in [100, 101] {
        store.history.pages.extend_from_slice(&[page; 16]);
        store.history.pages.extend_from_slice(&400f32.to_le_bytes());
        store.history.pages.extend_from_slice(&300f32.to_le_bytes());
    }
    let current = store.page(1).unwrap();
    for (source, expected) in [
        (
            "#import \"form.typ\": cover\n#cover(\n  \"表紙の^題名\",\n  (),\n)",
            (40., 50.),
        ),
        ("#cover^(\"表紙の題名\")", (10., 50.)),
        (
            "#cover(\n  (\"20^31\", \"04\", \"07\"), // first\n  (\"2031\", \"04\", \"25\"),\n)",
            (30., 90.),
        ),
        ("#cover((\"2031\", \"0^4\", \"25\"))", (90., 140.)),
        (
            "#cover((group: \"^A\", team: \"7\", id: \"7007\"))",
            (10., 180.),
        ),
        ("#cover((team: \"^7\", id: \"7007\"))", (80., 180.)),
        ("#cover((team: \"7\", id: \"7007^\"))", (170., 180.)),
        ("#cover((department: \"資料^編集部\"))", (60., 220.)),
        (
            "#align(center)[#text(size: 20pt, \"表紙^の題名\")]",
            (30., 50.),
        ),
        ("#set document(title: \"表紙の題^名\")", (50., 50.)),
    ] {
        let hint = cover_hint(source).unwrap_or_else(|| panic!("missing hint for {source}"));
        assert_eq!(
            store.find_cover(&hint),
            Some((0, expected.0, expected.1)),
            "{source}"
        );
    }
    for source in [
        "#cover(\"20^31\")",
        "#cover((\"20^31\", \"04\", \"20\"))",
        "#cover(\"^未掲載\")",
    ] {
        assert!(
            store.find_cover(&cover_hint(source).unwrap()).is_none(),
            "{source}"
        );
    }
    assert!(Arc::ptr_eq(&current, &store.page(1).unwrap()));
}

#[test]
fn cover_lookup_leaves_nonprinting_code_and_body_sync_alone() {
    for source in [
        "#import \"for^m.typ\": cover",
        "#set text(font: \"Fami^ly\")",
        "#text(font: \"Fami^ly\")[sample]",
        "#image(\"ima^ge.svg\")",
        "#cover(\"題名\", // comm^ent\n  ())",
        "#cover(\"a\\\"^b\")",
        "#pagebreak()\n#text(\"本文^です\")",
        "#text(size: 10pt)[表紙^です]",
        "#cover(\"item|a^mount\")",
    ] {
        assert!(cover_hint(source).is_none(), "{source}");
    }
    assert!(cover_hint(&format!("{}#cover(\"^title\")", " ".repeat(8193))).is_none());
}

fn test_line(text: &str) -> Run {
    Run {
        text: text.into(),
        style: None,
        aligned: true,
        joined: false,
        end: text.chars().count() as f32 * 10.,
        glyphs: text
            .chars()
            .enumerate()
            .map(|(i, c)| Glyph {
                id: c as u32,
                x: i as f32 * 10.,
            })
            .collect(),
    }
}
