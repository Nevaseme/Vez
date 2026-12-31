// SPDX-License-Identifier: GPL-3.0-or-later
//! Keep a native PE image mapped while Setup replaces the legacy controller.
#![windows_subsystem = "windows"]

fn main() {
    std::thread::sleep(std::time::Duration::from_secs(3));
}
