        // Resolve before selecting a word. Run the jump after the usual
        // selection notifications, with a caret at the actual click.
        let preview_jump = if click_count == 2
            && is_singleton
            && !modifiers.modified()
            && text_hitbox.is_hovered(window)
            && hint_glyph.is_none()
            && point_for_position.as_valid().is_some()
        {
            cx.try_global::<crate::hover_popover::PreviewDoubleClick>()
                .and_then(|hook| (hook.0)(editor, cx))
        } else {
            None
        };
        if preview_jump.is_some() {
            click_count = 1;
        }
