// SPDX-License-Identifier: GPL-3.0-or-later
pub fn valid_folder(name: &str) -> bool {
    name.len() < 256
        && (name.is_empty()
            || name.split('/').all(|s| {
                !s.is_empty()
                    && s == s.trim()
                    && !s.ends_with('.')
                    && !s.contains([':', '\\', '"', '<', '>', '|', '*', '?', '$'])
                    && !s.chars().any(char::is_control)
            }))
}
