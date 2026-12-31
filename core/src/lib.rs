// SPDX-License-Identifier: GPL-3.0-or-later
//! The editor and this crate compile exactly the same manuscript checks.
mod bib_files;
pub mod bib_verify;
pub mod companion;
#[cfg(any(unix, test))]
#[path = "../../src/desktop_bundle.rs"]
mod desktop_bundle;
mod evidence_command;
pub mod fix_command;
use companion as preview_platform;
pub use evidence_command::evidence;
#[path = "../../src/compiler.rs"]
mod compiler;
#[path = "../../src/paper_table.rs"]
mod paper_table;
#[path = "../../src/paper.rs"]
mod paper;
#[path = "../../src/paper_bib.rs"]
mod paper_bib;
#[path = "../../src/paper_citations.rs"]
mod paper_citations;
#[path = "../../src/paper_claims.rs"]
mod paper_claims;
#[path = "../../src/paper_compare.rs"]
mod paper_compare;
#[path = "../../src/paper_compile.rs"]
mod paper_compile;
#[path = "../../src/paper_evidence.rs"]
mod paper_evidence;
#[path = "../../src/paper_fonts.rs"]
mod paper_fonts;
#[path = "../../src/paper_links.rs"]
mod paper_links;
#[path = "../../src/paper_lint.rs"]
mod paper_lint;
#[path = "../../src/paper_mapping.rs"]
mod paper_mapping;
#[path = "../../src/paper_number.rs"]
mod paper_number;
#[path = "../../src/paper_packages.rs"]
mod paper_packages;
#[path = "../../src/paper_pdf.rs"]
mod paper_pdf;
#[path = "../../src/paper_profile.rs"]
mod paper_profile;
#[path = "../../src/paper_project.rs"]
mod paper_project;
#[path = "../../src/paper_quotes.rs"]
mod paper_quotes;
#[path = "../../src/paper_scan.rs"]
mod paper_scan;
#[path = "../../src/paper_paths.rs"]
mod preview_root;
#[allow(dead_code)]
#[path = "../../src/research_inputs.rs"]
mod research_inputs;

pub use paper::{
    RULES, check, compare, diagnostic_diff, export, revalidate, revalidate_with, status, verify,
};
pub use paper_citations::{ReferenceOptions, references};
pub use preview_root::plain;
