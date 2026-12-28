// SPDX-License-Identifier: GPL-3.0-or-later
use std::{fs, path::Path, time::Duration};

const INTERVAL: Duration = Duration::from_secs(6 * 3600);

// The assembly generation keeps old installers' compatibility checks intact.
// Rollback slots can still contain a pre-Vez editor.
pub fn release_label(version: &str) -> String {
    if let Some(product) = version.strip_prefix("3.") {
        format!("Vez {product}")
    } else if version.is_empty() {
        String::new()
    } else {
        let old = version.split('.').take(3).collect::<Vec<_>>().join(".");
        format!("Zed Typst {old}")
    }
}

// Match Manager.Due. The worker checks again under its lock, including
// consent and any manual check performed while the editor was asleep.
pub fn delay(root: &Path, first: bool) -> Duration {
    if first && !root.join("shortcuts-vez").is_file() {
        return Duration::ZERO; // first launch after an in-place upgrade
    }
    let age = |file: &fs::Metadata| file.modified().ok()?.elapsed().ok();
    let checked = fs::metadata(root.join("checked"))
        .ok()
        .as_ref()
        .and_then(age);
    let retry = fs::metadata(root.join("retry"))
        .ok()
        .and_then(|m| Some((m.len(), age(&m)?)));
    remaining(checked, retry, first)
}

fn remaining(checked: Option<Duration>, retry: Option<(u64, Duration)>, first: bool) -> Duration {
    let normal = checked
        .map(|t| INTERVAL.saturating_sub(t))
        .unwrap_or_default();
    let backoff = retry
        .map(|(count, t)| {
            let minutes = match count {
                1 => 15,
                2 => 60,
                _ => 360,
            };
            Duration::from_secs(minutes * 60).saturating_sub(t)
        })
        .unwrap_or_default();
    let wait = normal.max(backoff);
    if wait.is_zero() {
        // Disabled, busy, or no timestamp written. Do not spin.
        return if first { Duration::ZERO } else { INTERVAL };
    }
    wait + Duration::from_secs(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn product_versions_survive_upgrades_and_rollback() {
        assert_eq!(release_label("3.0.1.0"), "Vez 0.1.0");
        assert_eq!(release_label("3.1.0.2"), "Vez 1.0.2");
        assert_eq!(release_label("2.9.13.0"), "Zed Typst 2.9.13");
        assert_eq!(release_label(""), "");
    }
    #[test]
    fn restart_preserves_the_deadline() {
        assert_eq!(remaining(None, None, true), Duration::ZERO);
        assert_eq!(remaining(Some(INTERVAL), None, true), Duration::ZERO);
        assert_eq!(
            remaining(Some(Duration::from_secs(5 * 3600)), None, true),
            Duration::from_secs(3601)
        );
        assert_eq!(remaining(Some(INTERVAL), None, false), INTERVAL);
    }
    #[test]
    fn retry_respects_both_clocks() {
        for (count, minutes) in [(1, 15), (2, 60), (3, 360)] {
            let retry = Some((count, Duration::from_secs(60)));
            assert_eq!(
                remaining(None, retry, true),
                Duration::from_secs(minutes * 60 - 59)
            );
            assert_eq!(
                remaining(Some(Duration::ZERO), retry, true),
                INTERVAL + Duration::from_secs(1)
            );
        }
    }
}
