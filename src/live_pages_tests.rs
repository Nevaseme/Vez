// SPDX-License-Identifier: GPL-3.0-or-later
//! Regression tests for live pages.
use super::*;

pub(super) fn cursor_frame(fingerprint: u8) -> Vec<u8> {
    // One page, no module changes. The last 8 bytes before the page table
    // describe the glyph cache and can vary independently of the page.
    let mut frame = b"diff-v1,".to_vec();
    frame.extend([0u8; 32]);
    frame.extend([fingerprint; 16]);
    frame.extend(595f32.to_le_bytes());
    frame.extend(842f32.to_le_bytes());
    let trailer: [i32; 33] = [
        0,
        0,
        -32,
        1,
        0,
        1,
        -24,
        0,
        -64,
        1,
        -24,
        1,
        -20,
        1,
        3,
        -116,
        0,
        5,
        -128,
        0,
        6,
        -128,
        0,
        4,
        -128,
        0,
        7,
        -60,
        0,
        i32::from_le_bytes(*b"tsvr"),
        0,
        -68,
        5,
    ];
    frame.extend(trailer.into_iter().flat_map(i32::to_le_bytes));
    frame
}

#[test]
fn scrollbar_jumps_to_pointer_in_one_click_in_short_and_long_documents() {
    for total in [2, 40, 1000] {
        let mut layout = Layout::new();
        layout.width = 620.;
        layout.height = 490.;
        layout.total = total;
        for y in [318., 161., 245.] {
            layout.scroll_to_pointer(y, None);
            let (top, h) = layout.thumb();
            assert!((top + h / 2. - y).abs() < 0.001);
        }
        layout.scroll_to_pointer(490., None);
        assert_eq!(layout.y, layout.max_y());
        layout.scroll_to_pointer(0., None);
        assert_eq!(layout.y, 0.);
    }
}
#[test]
fn scrollbar_grip_stays_under_pointer_and_clamps_outside_window() {
    let mut layout = Layout::new();
    layout.width = 480.;
    layout.height = 580.;
    layout.total = 100;
    layout.scroll_to_pointer(155., Some(6.));
    assert!((layout.thumb().0 - 149.).abs() < 0.001);
    layout.scroll_to_pointer(650., Some(6.));
    assert_eq!(layout.y, layout.max_y());
    layout.scroll_to_pointer(-30., Some(6.));
    assert_eq!(layout.y, 0.);
    layout.height = 20.;
    layout.scroll_to_pointer(19., None);
    assert_eq!(layout.y, 0.);
}
#[test]
fn a_drag_returning_to_the_origin_is_still_a_selection() {
    let mut drag = false;
    assert!(is_click(&mut drag, (1., 0.), 1.));
    assert!(!is_click(&mut drag, (1., 0.), 2.));
    assert!(!is_click(&mut drag, (0., 0.), 2.));
    assert!(is_click(&mut false, (3., 0.), 0.5));
}

#[test]
fn resizing_keeps_the_center_even_on_deep_mixed_pages() {
    let mut l = sample();
    l.y = l.top(34) + 125.;
    let center = |l: &Layout| l.hit(l.width / 2., l.height / 2.).unwrap();
    let p = center(&l);
    for (w, h) in [(870., 510.), (610., 460.), (1200., 750.)] {
        l.resize_viewport(w, h);
        l.update_size(8, PageSize { w: 400., h: w });
        let q = center(&l);
        assert_eq!(p.0, q.0);
        assert!((p.1 - q.1).abs() < 0.05 && (p.2 - q.2).abs() < 0.05);
    }
    l.resize_viewport(0., 0.);
    assert_eq!(l.width, 1200.);
}
#[test]
fn zoom_keeps_mouse_location_and_does_not_scale_page_gaps() {
    let mut l = sample();
    l.y = l.top(12) - 4.;
    l.resize(l.width, l.height, 1.5, (300., 0.));
    assert!((l.top(12) - l.y - 4.).abs() < 0.01);
    let p = l.hit(240., 320.).unwrap();
    l.resize(l.width, l.height, 2., (240., 320.));
    let q = l.hit(240., 320.).unwrap();
    assert_eq!(p.0, q.0);
    assert!((p.1 - q.1).abs() < 0.01 && (p.2 - q.2).abs() < 0.01);
}

#[test]
fn page_hint_follows_the_edited_page_and_resets_on_unknown_data() {
    let mut h = delta::Store::default();
    let mut frame = cursor_frame(7);
    let first = frame[40..64].to_vec();
    frame.splice(64..64, first);
    let n = frame.len();
    for (word, value) in [
        (2, -56i32),
        (3, 2),
        (8, -88),
        (15, -140),
        (18, -152),
        (21, -152),
        (24, -152),
    ] {
        let offset = n - 132 + word * 4;
        frame[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    assert!(!h.apply(&frame));
    assert_eq!(h.history.preferred(), None);
    frame[64] ^= 1;
    assert!(!h.apply(&frame));
    assert_eq!(h.history.preferred(), Some(1));
    frame[40] ^= 1;
    assert!(!h.apply(&frame));
    assert_eq!(h.history.preferred(), Some(0));
    assert!(h.history.only_one());
    frame[40] ^= 1;
    frame[64] ^= 1;
    assert!(!h.apply(&frame));
    assert!(!h.history.only_one());
    frame[56] ^= 1;
    assert!(!h.apply(&frame));
    assert!(!h.history.only_one());
    assert!(!h.apply(b"new,"));
    assert!(!h.history.only_one());
    assert_eq!(h.history.preferred(), None);
}

#[test]
fn full_frames_reset_history_and_seed_the_next_comparison() {
    let mut history = delta::Store::default();
    let initial = cursor_frame(42);
    let mut reset = initial.clone();
    reset.splice(..8, b"new,".iter().copied());
    assert!(!history.apply(&reset));
    assert!(history.apply(&initial));
    assert!(!history.apply(&reset));
    assert!(!history.apply(&cursor_frame(43)));
    assert!(history.history.only_one());
}
#[test]
fn garbage_collection_alone_does_not_export_pages() {
    let mut history = delta::Store::default();
    let mut frame = cursor_frame(42);
    assert!(!history.apply(&frame));
    // Tinymist retires one 16-byte vector after an edit. The page
    // table and the three other module lists are unchanged.
    frame.splice(8..8, [57; 16]);
    let n = frame.len();
    frame[n - 72..n - 68].copy_from_slice(&(-132i32).to_le_bytes());
    frame[n - 68..n - 64].copy_from_slice(&1i32.to_le_bytes());
    assert!(history.apply(&frame));
    frame[56] ^= 1;
    assert!(!history.apply(&frame));
    frame[n - 68..n - 64].copy_from_slice(&2i32.to_le_bytes());
    assert!(!history.apply(&frame));
}

#[test]
fn preview_coordinates_count_non_bmp_characters_once() {
    assert_eq!(preview_column(["A😀", "星図𝑥"].into_iter()), 5);
    assert_eq!(preview_column([""].into_iter()), 0);
}

#[test]
fn cursor_is_visible_without_scrolling_and_tracks_zoom() {
    let mut l = sample();
    let position = parse_jump(b"jump,1 90 120", 0).unwrap();
    l.jump(position.0, position.1, position.2);
    assert_eq!(l.y, 0.);
    assert_eq!(l.cursor_on(0, Some(position)), Some((90., 120.)));
    assert_eq!(l.cursor_on(1, Some(position)), None);
    assert_eq!(l.cursor_on(0, None), None);
    assert_eq!(l.cursor_on(0, Some((0, 900., 10.))), None);
    l.resize(620., 800., 2., (0., 0.));
    assert_eq!(l.cursor_on(0, Some(position)), Some((180., 240.)));
    assert_eq!(l.cursor_on(3, Some((3, 50., 60.))), Some((75., 90.)));
}

#[test]
fn only_unchanged_cursor_frames_can_skip_export() {
    let mut history = delta::Store::default();
    let mut frame = cursor_frame(1);
    assert!(!history.apply(&frame));
    assert!(history.apply(&frame));
    frame[32] = 17;
    assert!(history.apply(&frame));
    frame[56..60].copy_from_slice(&420f32.to_le_bytes());
    assert!(!history.apply(&frame));
    assert!(!history.apply(&cursor_frame(2)));
    for end in [68, 56, 44, 32] {
        let mut changed = cursor_frame(2);
        let pos = changed.len() - end;
        changed[pos] = 1;
        assert!(!history.apply(&changed));
    }
}

#[test]
fn reconnect_or_unknown_format_forces_a_new_export() {
    let mut history = delta::Store::default();
    let frame = cursor_frame(3);
    assert!(!history.apply(&frame));
    for n in 0..frame.len() {
        assert!(!history.apply(&frame[..n]));
        assert!(!history.apply(&frame));
    }
    for offset in [120, 116, 16, 12, 4] {
        let mut invalid = frame.clone();
        invalid[frame.len() - offset] = 0xff;
        assert!(!history.apply(&invalid));
        assert!(!history.apply(&frame));
    }
    assert!(!history.apply(b"new,"));
    assert!(!history.apply(&frame));
}

// Reassemble the same strips as GPUI for pixel-level assertions.
fn rasterize(encoded: &str, width: u32, previous: Option<(&Scene, &[u8])>) -> Result<Bitmap> {
    let mut b = super::rasterize(encoded, width, previous.map(|p| p.0))?;
    let old: Vec<_> = previous
        .into_iter()
        .map(|(s, buf)| Strip {
            rows: 0..s.height as usize,
            image: buf.to_vec(),
        })
        .collect();
    let strips = b.strips(&old, |v| Some(v.as_slice()), |_, _, data| Ok(data))?;
    b.bgra = strips.into_iter().flat_map(|s| s.image).collect();
    Ok(b)
}

fn sample() -> Layout {
    let mut l = Layout::new();
    l.total = 40;
    l.resize(620., 800., 1., (0., 0.));
    l.set_size(0, PageSize { w: 600., h: 800. });
    l.set_size(3, PageSize { w: 800., h: 400. });
    l
}

#[test]
fn typing_batches_only_the_known_unchanged_neighbor() {
    use std::time::{Duration, Instant};
    let now = Instant::now();
    let batch = PageBatch::start(None, 1, 20, now);
    assert!(!batch.waits(1, 20));
    assert!(batch.waits(0, 20));
    assert!(!batch.waits(0, 19));
    let continued = PageBatch::start(Some(batch), 1, 21, now + Duration::from_millis(110));
    assert!(continued.waits(0, 20));
    assert!(!PageBatch::start(Some(continued), 0, 22, now).waits(1, 20));
    let last = PageBatch::start(Some(continued), 1, 25, now + Duration::from_millis(590));
    assert!(last.delay(now + Duration::from_millis(590)) <= Duration::from_millis(10));
}

#[test]
fn jumping_before_an_export_error_does_not_evict_the_last_image() {
    let mut l = Layout::new();
    l.resize(600., 640., 1., (0., 0.));
    l.set_count(40);
    l.y = l.top(6) + 70.;
    let mut pages = BTreeMap::from([(6, "last valid page")]);
    l.y = l.top(32);
    let (first, end) = l.cache_span(&pages);
    pages.retain(|&i, _| i >= first.saturating_sub(1) && i <= end + 1);
    assert_eq!(pages.get(&6), Some(&"last valid page"));
    pages.insert(32, "fixed preview");
    assert_eq!(l.cache_span(&pages), (32, 32));
}

#[test]
fn compile_error_keeps_current_position_and_limits_scroll_to_rendered_pages() {
    let mut l = Layout::new();
    l.resize(600., 640., 1., (0., 0.));
    l.set_count(40);
    let mut pages = BTreeMap::from([(6, ()), (7, ())]);
    l.y = l.top(6) + 57.;
    let pos = l.bookmark();
    l.clamp_cached(&pages);
    assert_eq!(l.bookmark(), pos);
    l.y = l.max_y();
    l.clamp_cached(&pages);
    assert_eq!(l.current(), 7);
    l.resize(380., 700., 1.5, (0., 0.));
    l.y = 0.;
    l.clamp_cached(&pages);
    assert_eq!(l.current(), 6);
    pages.clear();
    l.clamp_cached(&pages);
    assert_eq!(l.current(), 6);
}

#[test]
fn visible_span_excludes_gaps_and_limits_tiny_pages() {
    let mut l = Layout::new();
    l.resize(120., 5., 1., (0., 0.));
    l.set_count(100_000);
    l.set_size(0, PageSize { w: 100., h: 20. });
    l.set_size(2, PageSize { w: 100., h: 45. });
    l.y = 30.;
    assert!(l.visible_span().is_none());
    assert!(l.neighbor(true, 100, 0).is_none());
    l.y = 64.;
    l.height = 60.;
    let (first, end) = l.visible_span().unwrap();
    assert_eq!((first.index, first.top, end), (2, 6., 2));
    l.height = 1200.;
    let (first, end) = l.visible_span().unwrap();
    assert_eq!((first.index, end, l.visible().count()), (2, 25, 24));
    assert_eq!(l.visible_pair(25, 100, 0), Some(2));
    assert_eq!(l.visible_pair(2, 100, 0), Some(3));
    assert_eq!(l.visible_pair(26, 100, 0), None);
}

#[test]
fn reverse_jump_ignores_blank_space_and_checks_strip_edges() {
    let mut strips = vec![
        Strip {
            rows: 0..40,
            image: vec![255u8; 40 * 100 * 4],
        },
        Strip {
            rows: 40..100,
            image: vec![255; 60 * 100 * 4],
        },
    ];
    strips[1].image[50 * 4] = 32;
    let hit = |x, y| {
        ink_at(&strips, 100, PageSize { w: 100., h: 100. }, x, y, |img| {
            Some(img.as_slice())
        })
    };
    assert!(hit(50., 39.));
    assert!(!hit(50., 80.));
    assert!(!hit(2., 40.));
    assert!(!hit(-1., 0.));
}
#[test]
fn one_page_mode_uses_the_number_shown_in_the_toolbar() {
    let mut l = sample();
    l.y = l.top(6) - 88.;
    assert_eq!(l.bookmark().index, 5);
    assert_eq!(l.current(), 6);
    assert_eq!(l.single_page(), 7);
}

#[test]
fn hidden_position_restores_zoom_and_manual_scroll_even_after_repagination() {
    let mut l = sample();
    l.resize(620., 800., 2., (0., 0.));
    l.x = 240.;
    l.y = l.top(7) + 640.;
    let bookmark = l.bookmark();
    let mut restored = sample();
    restored.resize(620., 800., bookmark.zoom, (0., 0.));
    restored.restore(bookmark);
    assert!((restored.y - l.y).abs() < 0.01);
    assert!((restored.x - l.x).abs() < 0.01);
    restored.set_count(2);
    restored.restore(bookmark);
    assert!(restored.visible().any(|r| r.index == 1));
    assert!(restored.y <= restored.max_y());
}

#[test]
fn only_one_neighbor_in_scroll_direction_within_budget() {
    let mut l = sample();
    assert_eq!(l.neighbor(true, 600, 0), Some(1));
    assert_eq!(l.neighbor(false, 600, 0), None);
    assert_eq!(l.neighbor(true, 600, MAX_CACHE - 128), None);
    assert_eq!(l.visible_pair(0, 600, 0), None);
    l.y = l.top(12) + 380.;
    assert_eq!(l.visible_pair(12, 600, 0), Some(13));
    assert_eq!(l.visible_pair(13, 600, 0), Some(12));
    assert_eq!(l.visible_pair(3, 600, 0), None);
    assert_eq!(l.visible_pair(12, 600, MAX_CACHE - 1), None);
    assert_eq!(l.visible_pair(12, 3072, 0), None);
    assert_eq!(l.neighbor(true, 600, 0), Some(14));
    assert_eq!(l.neighbor(false, 600, 0), Some(11));
    l.y = l.max_y();
    assert_eq!(l.neighbor(true, 600, 0), None);
}
#[test]
fn long_mixed_document_reindexes_only_on_page_size_changes() {
    let mut l = Layout::new();
    l.resize(620., 800., 1., (0., 0.));
    l.set_count(1200);
    for i in 0..l.total {
        l.set_size(
            i,
            PageSize {
                w: 600.,
                h: if i % 2 == 0 { 800. } else { 400. },
            },
        );
    }
    assert_eq!(l.top(1000), GAP + 610000.);
    l.set_size(1, PageSize { w: 600., h: 800. });
    assert_eq!(l.top(1000), GAP + 610400.);
    l.jump(1198, 240., 100.);
    assert_eq!(l.visible().next().unwrap().index, 1197);
    l.set_count(100);
    l.clamp();
    assert_eq!(l.visible().last().unwrap().index, 99);
    assert!(l.size(101) == l.size(0));
    l.resize(620., 800., 2., (0., 0.));
    assert_eq!(l.top(100), GAP + 121800.);
}
#[test]
fn always_follow_centers_typing_clicks_and_manual_reveals() {
    use CursorSync::*;
    let mut l = sample();
    for action in [Follow, Click, Reveal, DoubleClick] {
        assert_eq!(action.auto_center(false), action == DoubleClick);
        l.y = l.top(5) + 20.;
        l.reveal_at(5, 120., 130., action.auto_center(true));
        assert_eq!(
            l.hit(l.left() + 120., l.height * 0.5),
            Some((5, 120., 130.))
        );
    }
}

#[test]
fn explicit_centering_is_repeatable_and_respects_document_edges() {
    let mut l = sample();
    l.jump(8, 80., 350.);
    let before = l.y;
    l.jump(8, 80., 380.);
    assert_eq!(l.y, before, "visible text stays put during Follow");
    for page in [8, 8, 27, 3] {
        l.reveal_at(page, 80., 350., true);
        let (index, _, y) = l.hit(l.left() + 80., l.height * 0.5).unwrap();
        assert!((y - 350.).abs() < 0.01);
        assert_eq!(index, page);
        l.y += 55.;
    }
    l.reveal_at(0, 50., 1., true);
    assert_eq!(l.y, 0.);
    l.reveal_at(l.total - 1, 50., 799., true);
    assert_eq!(l.y, l.max_y());
}
#[test]
fn mixed_pages_source_coordinates_are_reversible() {
    let mut l = sample();
    l.jump(11, 42., 350.);
    let y = l.top(11) - l.y + 350.;
    assert_eq!(l.hit(l.left() + 42., y), Some((11, 42., 350.)));
    l.resize(620., 800., 2., (105., y));
    let (page, x, py) = l.hit(105., y).unwrap();
    assert_eq!(page, 11);
    assert!((x - 95.).abs() < 0.05 && (py - 350.).abs() < 0.05);
    l.jump(3, 510., 200.);
    assert!(l.visible().any(|p| p.index == 3));
}
#[test]
fn page_gaps_margins_and_viewport_bounds() {
    let mut l = sample();
    assert!(l.hit(12., 5.).is_none() && l.hit(1., 80.).is_none());
    l.y = 785.;
    assert!(l.hit(32., 29.).is_none());
    assert_eq!(l.hit(32., 45.), Some((1, 22., 10.)));
    l.y = 1e8;
    l.clamp();
    assert_eq!(l.visible().last().unwrap().index, 39);
    l.total = 1;
    l.clamp();
    assert!(l.y <= 20.);
    l.total = 0;
    l.clamp();
    assert!(l.visible().next().is_none());
}
#[test]
fn conflicting_coordinates_are_not_a_cursor_target() {
    assert_eq!(parse_jump(b"jump,1 20 30,1 20 30", 0), Some((0, 20., 30.)));
    assert_eq!(parse_jump(b"jump,1 20 30,1 20 40", 0), None);
    assert_eq!(parse_jump(b"jump,1 0 0,3 1 1", 1), None);
    assert_eq!(parse_jump(b"jump,1 0 0,3 1 1,2 9 2", 1), Some((1, 9., 2.)));
}

#[test]
fn nearest_valid_jump_tracks_the_reading_page() {
    let msg = b"jump,2 11 20,8 nan 4,8 -3 5,9 2 17,12 6 12";
    assert_eq!(parse_jump(msg, 7), Some((8, 2., 17.)));
    assert_eq!(parse_jump(msg, 0), Some((1, 11., 20.)));
    assert_eq!(parse_jump(msg, 11), Some((11, 6., 12.)));
}

#[test]
fn paused_preview_accepts_only_explicit_jumps() {
    use CursorSync::*;
    for click_only in [false, true] {
        assert!(!Follow.allowed(false, click_only));
        assert!(!Click.allowed(false, click_only));
        assert!(Reveal.allowed(false, click_only));
        assert!(Reveal.allowed(true, click_only));
        assert!(DoubleClick.allowed(false, click_only));
        assert!(DoubleClick.allowed(true, click_only));
        assert!(Click.allowed(true, click_only));
        assert_eq!(Follow.allowed(true, click_only), !click_only);
    }
}

#[test]
fn rapid_source_clicks_keep_the_marker_visible() {
    let start = Instant::now();
    let mut marker = CursorMarker::default();
    let mut selecting = None;
    for i in 1..=15usize {
        let key = (i, i / 3);
        let sync = CursorSync::selection(&mut selecting, key, true).unwrap();
        assert_eq!(CursorSync::selection(&mut selecting, key, false), None);
        marker.prepare(sync);
        let now = start + Duration::from_millis(80 * i as u64);
        let hit = (0, 10. + (i / 3) as f32, 20.);
        assert!(marker.show(hit, now));
        assert_eq!(marker.frames(now, 800.).count(), i.min(5));
        assert_eq!(marker.frames(now, 800.).last(), Some((hit, 2., 0x66bab7ff)));
    }
    let end = start + Duration::from_millis(1600);
    assert_eq!(
        marker.frames(end - Duration::from_millis(1), 800.).count(),
        1
    );
    assert_eq!(marker.frames(end, 800.).count(), 0);
}

#[test]
fn clicking_selected_text_needs_no_separate_release_event() {
    let mut selecting = None;
    for id in 1..=3 {
        assert_eq!(
            CursorSync::selection(&mut selecting, (id, 7), true),
            Some(CursorSync::Click)
        );
    }
}

#[test]
fn dragging_typing_and_remote_selections_do_not_replay_clicks() {
    let mut selecting = None;
    for (key, local_pending, expected) in [
        ((1, 7), false, Some(CursorSync::Follow)),
        ((2, 7), true, Some(CursorSync::Click)),
        ((2, 7), true, None),
        ((2, 8), true, Some(CursorSync::Follow)),
        ((2, 8), false, None),
        ((2, 9), false, Some(CursorSync::Follow)),
        ((3, 1), false, Some(CursorSync::Follow)),
    ] {
        assert_eq!(
            CursorSync::selection(&mut selecting, key, local_pending),
            expected
        );
    }
}

#[test]
fn continuous_typing_does_not_repeat_the_animation() {
    let start = Instant::now();
    let mut marker = CursorMarker::default();
    marker.show((0, 0., 20.), start);
    for i in 1..=30 {
        let now = start + Duration::from_millis(i * 80);
        marker.prepare(CursorSync::Follow);
        marker.show((0, i as f32, 20.), now);
        assert_eq!(marker.frames(now, 800.).count(), usize::from(i < 5));
    }
    let now = start + Duration::from_secs(3);
    marker.show((0, 40., 20.), now);
    assert_eq!(marker.frames(now, 800.).count(), 1);
}

#[test]
fn reveal_same_position_and_stop_requesting_frames() {
    let mut marker = CursorMarker::default();
    let now = Instant::now();
    for i in 0..2 {
        marker.prepare(CursorSync::Reveal);
        assert!(marker.show((1, 30., 50.), now + Duration::from_millis(i * 100)));
    }
    assert_eq!(
        marker
            .frames(now + Duration::from_millis(210), 700.)
            .count(),
        2
    );
    assert_eq!(
        marker
            .frames(now + Duration::from_millis(500), 700.)
            .count(),
        0
    );
}

#[test]
fn previous_clicks_stay_on_their_own_pages_until_expiry() {
    let mut marker = CursorMarker::default();
    let t = Instant::now();
    for i in 0..50 {
        marker.prepare(CursorSync::Click);
        assert!(marker.show((i, 20., 10.), t + Duration::from_millis(i as u64)));
    }
    let now = t + Duration::from_millis(100);
    assert_eq!(marker.frames(now, 800.).count(), 32);
    assert_eq!(marker.frames(now, 800.).next().unwrap().0, (18, 20., 10.));
    assert_eq!(
        marker.frames(t + Duration::from_millis(449), 800.).count(),
        0
    );
}

#[test]
fn only_finite_one_based_jumps() {
    assert_eq!(parse_jump(b"jump,12 32 57.2", 0), Some((11, 32., 57.2)));
    for v in [
        "jump,0 13 42",
        "jump,1 nan 42",
        "jump,1 44 inf",
        "new,abc",
        "jump,100001 0 1",
    ] {
        assert!(parse_jump(v.as_bytes(), 0).is_none(), "{v}");
    }
}
#[test]
fn svg_has_expected_pixel_order_and_bounds() {
    let svg = STANDARD.encode(br##"<svg xmlns="http://www.w3.org/2000/svg" width="595pt" height="842pt" viewBox="0 0 595 842"><path fill="#ef2626" d="M0 0 H595 V842 H0 Z"/></svg>"##);
    let b = rasterize(&svg, 600, None).unwrap();
    assert_eq!(&b.bgra[0..4], &[38, 38, 239, 255]);
    assert_eq!(b.size, PageSize { w: 595., h: 842. });
    assert_eq!(b.width, 600);
    assert_eq!(b.height, 850);
    assert_eq!(b.bgra.len(), 600 * 850 * 4);
    assert!(b.bgra.len() < MAX_CACHE);
    assert!(rasterize("invalid!", 400, None).is_err());
    assert!(rasterize(&STANDARD.encode("not SVG"), 400, None).is_err());
}

fn svg(body: &str) -> String {
    STANDARD.encode(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="120pt" height="240pt" viewBox="0 0 120 240">{body}</svg>"#))
}

fn text_groups(shift: f32, color: &str, d: &str) -> String {
    let mut body = String::new();
    for i in 0..10 {
        let x = 12.12109375 + shift + (i % 5) as f32 * 16.2;
        let y = if i < 5 { 36.578125 } else { 47.123046875 };
        body.push_str(&format!(r##"<g transform="matrix(1 0 0 -1 {x} {y})"><use xlink:href="#g1" x="0" y="0" fill="{color}" fill-rule="nonzero"/><use xlink:href="#g1" x="4.5234375" y="0" fill="{color}" fill-rule="nonzero"/></g>"##));
    }
    svg(&format!(
        r##"{body}<defs><symbol id="g1" overflow="visible"><path d="{d}"/></symbol></defs>"##
    ))
}
#[test]
fn shifted_viewbox_does_not_use_untransformed_outlines() {
    let base = String::from_utf8(
        STANDARD
            .decode(text_groups(0., "#000000", "M0 0h8v8Z"))
            .unwrap(),
    )
    .unwrap();
    for (replacement, accepted) in [
        ("0 0 120 240", true),
        ("5 0 120 240", false),
        ("0 0 240 480", false),
    ] {
        let xml = base.replace("0 0 120 240", replacement);
        let doc = usvg::roxmltree::Document::parse(&xml).unwrap();
        assert_eq!(PageSource::read(&doc).unwrap().unit_viewbox, accepted);
    }
}

#[test]
fn reflow_reuses_outlines_at_fractional_origins() {
    let path = "M0 0Q1 8 4 10L5 2Z";
    let page = |s| text_groups(s, "#000000", path);
    for width in [81, 203, 512] {
        let mut before = rasterize(&page(0.), width, None).unwrap();
        let sc = before.scene.as_mut().unwrap();
        let Layers::Parsed(nodes) = &sc.layers else {
            panic!()
        };
        sc.layers = Layers::Indexed(
            nodes
                .iter()
                .map(|n| rows(n, width as f32 / sc.size.w, sc.height as usize))
                .collect(),
        );
        for shift in [0.375, 2.060546875, 0.9] {
            let prev = before.scene.as_deref().unwrap();
            let now = rasterize(&page(shift), width, Some((prev, &before.bgra))).unwrap();
            assert!(now.patched);
            let current = now.scene.as_deref().unwrap();
            assert_eq!(current.outlines.len(), 1);
            if let Some(old) = prev.outlines.get("g1") {
                assert!(Arc::ptr_eq(old, &current.outlines["g1"]));
            }
            let reference = rasterize(&page(shift), width, None).unwrap();
            assert!(reference.bgra == now.bgra);
            before = now;
        }
        for after in [
            text_groups(1., "#aabbcc", path),
            text_groups(2., "#000000", "M0 0h8v8Z"),
        ] {
            let got = rasterize(
                &after,
                width,
                Some((before.scene.as_deref().unwrap(), &before.bgra)),
            )
            .unwrap();
            assert!(got.bgra == rasterize(&after, width, None).unwrap().bgra);
        }
    }
}

fn compare(before: &str, after: &str, width: u32, expect_reuse: bool) {
    let previous = rasterize(before, width, None).unwrap();
    let prior = previous
        .scene
        .as_deref()
        .map(|s| (s, previous.bgra.as_slice()));
    let full = rasterize(after, width, None).unwrap();
    let result = rasterize(after, width, prior).unwrap();
    assert_eq!(
        result.reused,
        expect_reuse,
        "width={width}, nodes={:?}, old={}, new={}",
        previous.scene.as_deref().map(|s| match &s.layers {
            Layers::Parsed(v) => v.len(),
            Layers::Indexed(v) => v.len(),
        }),
        before.len(),
        after.len()
    );
    assert_eq!(result.bgra.len(), full.bgra.len());
    let different = result.bgra.iter().zip(&full.bgra).position(|(x, y)| x != y);
    assert_eq!(different, None, "first mismatched byte at width {width}");
}

#[test]
fn dark_rows_handle_partial_blocks_and_overlapping_photos() {
    let mut data = vec![255; 11 * 2 * 4];
    darken(
        &mut data,
        11,
        PageSize { w: 11., h: 2. },
        &[[4., 0., 7., 1.], [1., 0., 6., 1.], [9., 0., 22., 1.]],
    );
    assert!(dark_paper(&data[..4]));
    assert!(white(&data[4..28]));
    assert!(dark_paper(&data[28..36]));
    assert!(white(&data[36..44]));
    assert!(dark_paper(&data[44..]));
    assert!(!dark_paper(&data));
}

#[test]
fn dark_paper_preserves_image_pixels_and_transforms_ink() {
    let page = svg(r#"<path fill="black" d="M10 5h10v10h-10Z"/>
        <g transform="translate(20 30)"><image width="20" height="20"
        xlink:href="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGN4aCIBAAMnAS6wVi8zAAAAAElFTkSuQmCC"/></g>"#);
    let normal = super::rasterize(&page, 240, None).unwrap();
    let dark = render_page(&page, 240, None, true).unwrap();
    let pixel = |b: &Bitmap, x: usize, y: usize| {
        let at: usize = (240 * y + x) * 4;
        <[u8; 4]>::try_from(&b.bgra[at..at + 4]).unwrap()
    };
    assert_eq!(pixel(&normal, 0, 0), [255; 4]);
    assert_eq!(pixel(&dark, 0, 0), [17, 17, 17, 255]);
    assert_eq!(pixel(&dark, 30, 20), [238, 238, 238, 255]);
    assert_eq!(pixel(&normal, 60, 80), [24, 52, 225, 255]);
    assert_eq!(pixel(&dark, 60, 80), pixel(&normal, 60, 80));
}

#[test]
fn strips_survive_edits_and_move_out_of_the_way_of_new_ink() {
    for dark in [false, true] {
        check_strip_updates(dark);
    }
}

fn check_strip_updates(dark: bool) {
    let mut old: Vec<Strip<Arc<Vec<u8>>>> = Vec::new();
    let mut prior = None;
    for (i, y) in [25, 22, 61, 61, 28].into_iter().enumerate() {
        let page = svg(&format!(
            r##"<path fill="#ffffff" d="M0 0h120v240H0Z"/>
            <path fill="blue" d="M9 198h50v15H9Z"/>
            <path fill="red" d="M9 {y}h50v10H9Z"/><defs/>"##
        ));
        let mut b = render_page(&page, 360, prior.as_deref(), dark).unwrap();
        let pieces = b
            .strips(
                &old,
                |v| Some(v.as_slice()),
                |_, _, data| Ok(Arc::new(data)),
            )
            .unwrap();
        let full = render_page(&page, 360, None, dark).unwrap();
        assert!(
            pieces
                .iter()
                .flat_map(|p| p.image.iter())
                .eq(full.bgra.iter())
        );
        match i {
            0 => assert_eq!(pieces[0].rows.end, 192),
            1 => {
                assert!(!Arc::ptr_eq(&pieces[0].image, &old[0].image));
                assert!(Arc::ptr_eq(&pieces[1].image, &old[1].image));
            }
            2 => assert_eq!(pieces[0].rows.end, 216),
            3 => assert!(
                pieces
                    .iter()
                    .zip(&old)
                    .all(|(a, b)| Arc::ptr_eq(&a.image, &b.image))
            ),
            _ => {}
        }
        prior = b.scene;
        old = pieces;
    }
}

#[test]
fn repeated_edits_shrink_the_upload_without_seams() {
    let mut old: Vec<Strip<Arc<Vec<u8>>>> = Vec::new();
    let mut previous = None;
    let mut uploads = Vec::new();
    for i in 0..5 {
        let page = svg(&format!(
            r##"<path fill="#ffffff" d="M0 0h120v240H0Z"/><path fill="#123456" d="M{} 27h12v5h-12Z"/><defs/>"##,
            i + 1
        ));
        let mut b = super::rasterize(&page, 360, previous.as_deref()).unwrap();
        b.scene.as_mut().unwrap().provisional = i > 0;
        let mut uploaded = 0;
        let parts = b
            .strips(
                &old,
                |v| Some(v.as_slice()),
                |_, _, data| {
                    uploaded += data.len();
                    Ok(Arc::new(data))
                },
            )
            .unwrap();
        uploads.push(uploaded);
        let full = super::rasterize(&page, 360, None).unwrap();
        assert!(
            parts
                .iter()
                .flat_map(|s| s.image.iter())
                .eq(full.bgra.iter())
        );
        for pair in parts.windows(2) {
            let cut = pair[0].rows.end;
            assert!(white(&full.bgra[(cut - 2) * 360 * 4..(cut + 2) * 360 * 4]));
        }
        previous = b.scene;
        old = parts;
    }
    assert!(uploads[2] > 0 && uploads[2] * 2 < uploads[1], "{uploads:?}");
    assert_eq!(uploads[2], uploads[4]);
}

#[test]
fn strip_above_a_figure_does_not_copy_the_figure() {
    let page = |x: usize| {
        svg(&format!(
            r##"
        <path d="M{x} 36h18v7H{x}Z" fill="#005ca2"/>
        <path d="M4 54h110v88H4Z" fill="#881144"/>
        <defs/>"##
        ))
    };
    let mut old = super::rasterize(&page(1), 360, None).unwrap();
    let strips = old
        .strips(
            &[],
            |v: &Arc<Vec<u8>>| Some(v.as_slice()),
            |_, _, pixels| Ok(Arc::new(pixels)),
        )
        .unwrap();
    assert!(strips[0].rows.end <= 162);
    let mut new = super::rasterize(&page(12), 360, old.scene.as_deref()).unwrap();
    assert!(new.patched);
    assert!(new.bgra.len() < 360 * 4 * 162);
    let mut bytes = 0;
    let output = new
        .strips(
            &strips,
            |v| Some(v.as_slice()),
            |_, _, pixels| {
                bytes += pixels.len();
                Ok(Arc::new(pixels))
            },
        )
        .unwrap();
    assert!(bytes > 0 && bytes <= 360 * 4 * 162);
    assert!(Arc::ptr_eq(&output[1].image, &strips[1].image));
    let full = super::rasterize(&page(12), 360, None).unwrap();
    assert!(
        output
            .iter()
            .flat_map(|s| s.image.iter())
            .eq(full.bgra.iter())
    );
}

#[test]
fn invisible_edits_keep_the_image() {
    let page = |x| {
        svg(&format!(
            r##"
        <path d="M{x} 10h10v10H{x}Z" fill="#123456"/>
        <path d="M0 0h60v80H0Z" fill="#778899"/>
        <defs/>"##
        ))
    };
    let mut a = super::rasterize(&page(5), 320, None).unwrap();
    let strips = a
        .strips(&[], |v: &Vec<u8>| Some(v.as_slice()), |_, _, data| Ok(data))
        .unwrap();
    let mut b = super::rasterize(&page(7), 320, a.scene.as_deref()).unwrap();
    assert!(b.reused && !b.changed.is_empty());
    let output = b
        .strips(
            &strips,
            |v| Some(v.as_slice()),
            |_, _, _| panic!("unexpected upload"),
        )
        .unwrap();
    let full = super::rasterize(&page(7), 320, None).unwrap();
    assert!(
        output
            .iter()
            .flat_map(|s| s.image.iter())
            .eq(full.bgra.iter())
    );
}

#[test]
fn control_points_beyond_the_ink_do_not_change_curve_clipping() {
    let shape = |x, y, angle| {
        STANDARD.encode(format!(
            r##"
        <svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
             width="120pt" height="180pt" viewBox="0 0 120 180">
        <g transform="translate({x}.237 {y}.7) rotate({angle})">
          <use xlink:href="#a" fill="#84005e"/>
        </g>
        <defs><symbol id="a" overflow="visible">
          <path d="M-4 -2c6 41 17 29 30 0L11 13Z"/>
        </symbol></defs></svg>"##
        ))
    };
    for w in [81, 233, 490] {
        compare(&shape(16, 134, 283), &shape(33, 157, 300), w, true);
    }
    let curve = |x| {
        svg(&format!(
            r##"
        <path d="M{x} 10c6 100 17 29 30 0L11 13Z" fill="#221100"/>
        <defs/>"##
        ))
    };
    compare(&curve(11), &curve(24), 360, true);
    let a = super::rasterize(&curve(11), 360, None).unwrap();
    let b = super::rasterize(&curve(24), 360, a.scene.as_deref()).unwrap();
    assert!(b.bgra.len() >= 360 * 4 * 330);
}

#[test]
fn local_edits_preserve_every_pixel() {
    let page = |x: i32, color: &str, width: i32| {
        svg(&format!(
            r##"
        <rect width="120" height="240" fill="#fffbdc"/>
        <path d="M5 12h49v30H5Z" fill="blue"/>
        <g transform="translate({x} 70.75)"><use xlink:href="#glyph" fill="{color}"/></g>
        <path stroke="#000" stroke-width="{width}" d="M8 80L105 83"/>
        <rect width="120" height="30" y="85" fill="#ee88ee" fill-opacity=".25"/>
        <path d="M2 180h100v28H2Z" fill="#991100"/>
        <defs><symbol id="glyph" overflow="visible"><path d="M2 0L28 25L10 31Z"/></symbol></defs>"##
        ))
    };
    let first = page(15, "red", 2);
    for width in [125, 320, 699] {
        compare(&first, &page(70, "blue", 5), width, true);
        compare(&first, &page(15, "red", 6), width, true);
        compare(&first, &first, width, true);
    }
    let resolved = |d: &str| {
        svg(&format!(
            r##"<use xlink:href="#a" y="25"/><defs><symbol id="a" overflow="visible"><path d="{d}"/></symbol></defs>"##
        ))
    };
    compare(
        &resolved("M5 5h20v12z"),
        &resolved("M5 5h12v10z"),
        384,
        true,
    );
    let empty = svg("");
    let text = svg(r#"<path d="M7 86h75v14H7Z" fill="red"/>"#);
    compare(&text, &empty, 411, true);
    compare(&empty, &text, 411, true);
}

fn check_patch(before: &str, after: &str, should_patch: bool) {
    let old = rasterize(before, 357, None).unwrap();
    let prior = old.scene.as_deref().map(|s| (s, old.bgra.as_slice()));
    let b = rasterize(after, 357, prior).unwrap();
    let reference = rasterize(after, 357, None).unwrap();
    assert_eq!(b.patched, should_patch);
    assert!(b.bgra == reference.bgra);
}

#[test]
fn changes_in_glyph_definitions_and_overlapping_ink() {
    let glyph = |id: &str, d: &str| {
        format!(r#"<symbol id="{id}" overflow="visible"><path d="{d}"/></symbol>"#)
    };
    let a = glyph("g123", "M0 0h6v9H0Z");
    let b = glyph("g456", "M0 0L10 0L4 9Z");
    let line = |id: &str, x: usize| {
        format!(
            r##"<g transform="translate({x} 77.113)"><g transform="scale(1 -1)"><use xlink:href="#{id}" x="1" y="0" fill="#ce064a" fill-rule="nonzero"/></g></g>"##
        )
    };
    let page = |line: &str, defs: &str| {
        svg(&format!(
            r##"<path fill="#ffffff" d="M0 0h120v240H0Z"/><g transform="translate(4 17)"><use xlink:href="#g123" fill="#00f"/></g>{line}<path stroke="#022" stroke-width="2" d="M7 75L110 73"/><path fill="#cfa" d="M5 191h90v13H5Z"/><defs>{defs}</defs>"##
        ))
    };
    let one = page(&line("g123", 12), &a);
    let two = page(&line("g456", 23), &format!("{b}{a}"));
    let none = page("", &a);
    check_patch(&one, &two, true);
    check_patch(&two, &one, true);
    check_patch(&one, &none, true);
    check_patch(&none, &two, true);
    check_patch(
        &one,
        &page(&line("g123", 12), &glyph("g123", "M1 1h3v4H1Z")),
        false,
    );
    check_patch(&one, &page(&line("g456", 13), &a), false);
    check_patch(&one, &page(&line("g123", 17), &format!("{a}{a}")), false);
}

#[test]
fn unsafe_to_splice_or_out_of_budget_uses_normal_rendering() {
    let page = |body: &str| {
        svg(&format!(
            r##"<path fill="#ffffff" d="M0 0h120v240H0Z"/>{body}<defs/>"##
        ))
    };
    let first = page(r#"<path fill="blue" d="M1 31h8v9H1Z"/>"#);
    for body in [
        r#"<style>path{fill:red}</style><path d="M1 31h8v9H1Z"/>"#,
        r#"<g opacity=".2"><path fill="red" d="M1 31h8v9H1Z"/></g>"#,
        r#"<path fill="red" id="outside" d="M1 31h8v9H1Z"/>"#,
        r#"<path fill="red" d="M1 1h118v238H1Z"/>"#,
    ] {
        check_patch(&first, &page(body), false);
    }
    let wide = page(&r#"<path fill="red" d="M1 31h8v9H1Z"/>"#.repeat(33));
    check_patch(&first, &wide, false);
}

#[test]
fn dense_page_reuses_ink_even_when_many_small_groups_move() {
    let page = |dx: usize, count: usize, glyph: &str| {
        let mut s = String::from(r##"<path fill="#ffffff" d="M0 0h120v240H0Z"/>"##);
        // The repeated glyphs exceed the parsed scene budget. An unchanged
        // line and two translucent paths overlap the moving groups.
        for y in 0..100 {
            s.push_str(&format!(r#"<g transform="translate(3 {})">"#, 2 * y));
            for x in 0..42 {
                s.push_str(&format!(r##"<use x="{x}" xlink:href="#g1"/>"##));
            }
            s.push_str("</g>");
        }
        s.push_str(r##"<path fill="#0055ee" fill-opacity=".5" d="M5 84h70v4H5Z"/>"##);
        for i in 0..count {
            s.push_str(&format!(
                r##"<g transform="translate({} {})"><use xlink:href="#g1"/></g>"##,
                i % 60 + dx,
                85 + i / 60
            ));
        }
        s.push_str(&format!(r##"<path fill="#ff2200" fill-opacity=".5" d="M5 87h67v6H5Z"/><defs><symbol id="g1" overflow="visible"><path d="{glyph}"/></symbol></defs>"##));
        svg(&s)
    };
    let d = "M0 0h1v3H0Z";
    let a = page(2, 180, d);
    let b = page(3, 183, d);
    check_patch(&a, &b, true);
    check_patch(&b, &page(0, 0, d), true);
    check_patch(&a, &page(2, 180, "M0 0h2v1H0Z"), false);
    check_patch(&a, &page(4, 310, d), false);
    compare(&a, &b, 384, true);
}

#[test]
fn full_render_for_effects_reflow_and_resizes() {
    let page = svg(r#"<rect width="20" height="20"/>"#);
    let effects = svg(r#"<g opacity="0.4"><rect width="40" height="10"/></g>"#);
    let clipped = svg(
        r##"<use xlink:href="#a"/><defs><symbol id="a"><path d="M1 1h10v15z"/></symbol></defs>"##,
    );
    compare(&page, &clipped, 300, false);
    compare(&page, &effects, 300, false);
    compare(&effects, &page, 300, false);
    compare(
        &page,
        &svg(r#"<rect width="120" height="230" fill="blue"/>"#),
        300,
        false,
    );
    let a = rasterize(&page, 360, None).unwrap();
    let b = rasterize(&page, 420, Some((a.scene.as_deref().unwrap(), &a.bgra))).unwrap();
    assert!(!b.reused);
    assert!(b.bgra == rasterize(&page, 420, None).unwrap().bgra);
}
