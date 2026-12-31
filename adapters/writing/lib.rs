// SPDX-License-Identifier: GPL-3.0-or-later
//! Editor-independent Typst transformations shared with the Vez editor.
//! The host owns the buffer version, user interaction, clipboard and undo stack.
#![forbid(unsafe_code)]

#[path = "../../src/figures.rs"]
pub mod figures;
#[path = "../../src/writing_formula.rs"]
pub mod formula;
#[path = "../../src/writing_image.rs"]
pub mod image;
#[path = "../../src/paper_table.rs"]
mod paper_table;
#[path = "../../src/writing_table.rs"]
pub mod table;

#[cfg(feature = "project")]
pub mod project;
