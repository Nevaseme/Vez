// SPDX-License-Identifier: GPL-3.0-or-later
//! Limits in logical pixels. Reports use the editor viewport, detached
//! documents and short inputs use the active display's usable area.
pub(super) fn report_size(
    summary: bool,
    lines: usize,
    line_height: f32,
    width: f32,
    height: f32,
) -> (f32, f32) {
    let (max_width, max_height, fraction) = if summary {
        (680_f32, 352_f32, 0.44)
    } else {
        (760_f32, 460_f32, 0.58)
    };
    // Include the title bar and some room for wrapped lines. Long results
    // scroll in the editor instead of growing the popover indefinitely.
    let content = 52. + (lines.clamp(3, 24) + 2) as f32 * line_height;
    (
        max_width.min((width - 32.).max(0.)),
        content.min(max_height).min(height * fraction),
    )
}

pub(super) fn window_size(input: bool, width: f32, height: f32) -> (f32, f32) {
    let (w, h) = if input {
        (560_f32, 190_f32)
    } else {
        (800., 850.)
    };
    (w.min(width * 0.82), h.min(height * 0.82))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_tracks_contents_and_never_fills_the_viewport() {
        for (width, height) in [(360., 320.), (960., 700.), (3840., 2160.)] {
            for summary in [false, true] {
                let (w, h) = report_size(summary, usize::MAX, 22., width, height);
                assert!(w <= width - 32. && h <= height * if summary { 0.44 } else { 0.58 });
                assert!(w <= 760. && h <= 460.);
                let (w, h) = window_size(summary, width, height);
                assert!(w <= width * 0.82 && h <= height * 0.82);
            }
        }
        let height = |lines| report_size(false, lines, 20., 1100., 920.).1;
        assert!(height(2) < height(12));
        assert_eq!(window_size(true, 1920., 1080.), (560., 190.));
    }
}
