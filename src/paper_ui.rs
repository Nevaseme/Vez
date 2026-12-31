// SPDX-License-Identifier: GPL-3.0-or-later
//! On-demand manuscript checks. Report files never supply paths or commands to Zed.
use super::*;
use editor::{SelectionEffects, scroll::Autoscroll};
use gpui::AsyncWindowContext;
use std::{collections::BTreeMap, path::Path};
use ui::vez_i18n::text as tr;

#[path = "paper_reader.rs"]
mod reader;
use reader::{Anchor, Stamp, Target};

#[derive(Clone, Copy)]
pub(super) enum Operation {
    Check,
    Open,
    Compare,
}

fn stale() -> &'static str {
    tr(
        "The manuscript or its settings changed. Run the check again.",
        "原稿または設定が変わりました。再検査してください。",
    )
}

// Rope snapshots share storage. Only the worker flattens dirty files, and only
// when the author requests a check. Never copy saved chapters on the UI thread.
fn snapshot(
    project: &Entity<Project>,
    root: &Path,
    cx: &App,
) -> Result<(
    BTreeMap<PathBuf, rope::Rope>,
    BTreeMap<PathBuf, Stamp<impl PartialEq + use<>>>,
)> {
    let mut edits = BTreeMap::new();
    let mut versions = BTreeMap::new();
    let mut bytes = 0;
    for entity in project.read(cx).opened_buffers(cx) {
        let buffer = entity.read(cx);
        let Some(file) = buffer.file().and_then(|file| file.as_local()) else {
            continue;
        };
        let path = file.abs_path(cx);
        if !path.starts_with(root) {
            continue;
        }
        if buffer.is_dirty() {
            bytes += buffer.len();
            ensure!(
                bytes <= 32 * 1024 * 1024,
                "{}",
                tr(
                    "Save your changes before checking more than 32 MiB of edits.",
                    "未保存のファイルが合計 32 MiB を超えています。保存してから検査してください。"
                )
            );
            edits.insert(path.clone(), buffer.as_rope().clone());
        }
        versions.insert(
            path,
            Stamp {
                version: (entity.entity_id(), buffer.version()),
                dirty: buffer.is_dirty(),
                conflict: buffer.has_conflict(),
            },
        );
    }
    Ok((edits, versions))
}

pub(super) fn run(
    ws: &mut Workspace,
    operation: Operation,
    win: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some((ed, main)) = ws
        .item_for_action(win, cx)
        .and_then(|item| item.act_as::<Editor>(cx))
        .and_then(|ed| Some((ed.clone(), path_of(&source(&ed, cx)?, cx)?)))
    else {
        ws.show_error(
            anyhow::anyhow!(
                "{}",
                tr(
                    "Open the main Typst file to check the manuscript.",
                    "検査する Typst 原稿のメインファイルを開いてください。",
                )
            ),
            cx,
        );
        return;
    };
    cx.spawn_in(win, async move |ws, cx| {
        if let Err(error) = inspect(&ws, &ed, main, operation, cx).await {
            ws.update(cx, |ws, cx| ws.show_error(error, cx)).ok();
        }
    })
    .detach();
}

async fn inspect(
    ws: &WeakEntity<Workspace>,
    ed: &Entity<Editor>,
    main: PathBuf,
    operation: Operation,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let selected = if matches!(operation, Operation::Open | Operation::Compare) {
        let Some(path) = writing_picker::select(false, false, cx).await?.pop() else {
            return Ok(());
        };
        Some(path)
    } else {
        None
    };
    let active = |ws: &Workspace, cx: &App| {
        ws.active_item(cx)
            .is_some_and(|item| item.item_id() == ed.entity_id())
            && source(ed, cx).and_then(|b| path_of(&b, cx)).as_ref() == Some(&main)
    };
    let (root, options, (edits, versions)) = ws.update(cx, |ws, cx| {
        ensure!(active(ws, cx), "{}", stale());
        let root = workspace_root(ws.project(), &main, cx)?;
        let snapshot = snapshot(ws.project(), &root, cx)?;
        anyhow::Ok((root, compiler_options(ws.project(), &main, cx), snapshot))
    })??;
    let current = |ws: &Workspace, report: &Value, cx: &mut App| {
        ensure!(
            workspace_root(ws.project(), &main, cx)? == root
                && compiler_options(ws.project(), &main, cx) == options,
            "{}",
            stale()
        );
        let (_, now) = snapshot(ws.project(), &root, cx)?;
        ensure!(
            reader::current(&root, report, &versions, &now),
            "{}",
            stale()
        );
        anyhow::Ok(())
    };
    let (base, entry, settings) = (root.clone(), main.clone(), options.clone());
    let (report, labels, targets) = cx
        .background_spawn(async move {
            let dirty = edits
                .into_iter()
                .map(|(path, text)| (path, text.to_string()))
                .collect();
            let exe = || Ok(preview_platform::tinymist()?);
            let report = match (operation, selected) {
                (Operation::Compare, Some(previous)) => {
                    reader::compare(&base, &entry, &settings, &dirty, exe, previous)?
                }
                (_, saved) => reader::inspect(&base, &entry, &settings, &dirty, exe, saved)?,
            };
            let (labels, targets) = rows(&report);
            anyhow::Ok((report, labels, targets))
        })
        .await?;
    let pick = ws.update_in(cx, |ws, win, cx| {
        current(ws, &report, cx)?;
        ensure!(
            active(ws, cx) && !ws.has_active_modal(win, cx),
            "{}",
            stale()
        );
        let title = match (operation, report["dirty"] == true) {
            (Operation::Compare, true) => {
                tr("Compare · Unsaved changes", "差分 · 未保存の変更を含む")
            }
            (Operation::Compare, false) => tr("Compare · Saved files", "差分 · 保存版"),
            (_, true) => tr(
                "Manuscript check · Unsaved changes",
                "原稿検査 · 未保存の変更を含む",
            ),
            (_, false) => tr("Manuscript check · Saved files", "原稿検査 · 保存版"),
        };
        anyhow::Ok(writing_picker::pick(ws, win, cx, title, labels))
    })??;
    let Ok(Some(index)) = pick.recv().await else {
        return Ok(());
    };
    let (target, page) = targets.into_iter().nth(index).context(stale())?;
    let location = target.as_ref().map(|target| root.join(&target.path));
    let base = root.clone();
    let settings = options.clone();
    let (report, summary) = cx
        .background_spawn(async move {
            paper::revalidate_with(&base, &settings, &report)?;
            let summary = if let Some(path) = location {
                ensure!(
                    preview_root::plain(&base, &path) && path.is_file(),
                    "{}",
                    stale()
                );
                None
            } else {
                Some(details(&report))
            };
            anyhow::Ok((report, summary))
        })
        .await?;
    ws.update(cx, |ws, cx| {
        ensure!(active(ws, cx), "{}", stale());
        current(ws, &report, cx)
    })??;
    let reveal = |ws: &Workspace, win: &mut Window, cx: &mut App| {
        let Some(page) = page else { return };
        let preview = ws
            .items_of_type::<Preview>(cx)
            .find(|p| path_of(&p.read(cx).root, cx).as_ref() == Some(&main));
        if let Some(preview) = preview {
            preview.update(cx, |p, cx| {
                if p.mode == Mode::Page && page > 0 && page <= p.pages as usize {
                    p.page = page as u32;
                    p.compile_pdf(win, false, cx);
                } else if let Some(live) = &p.live {
                    live.update(cx, |view, cx| view.go_to_page(page, cx));
                }
            });
        }
    };
    let Some(target) = target else {
        ws.update_in(cx, |ws, win, cx| reveal(ws, win, cx))?;
        return report_ui::show(ws, "tm-summary", summary.context(stale())?, None, cx);
    };
    let path = root.join(&target.path);
    if let Anchor::Pdf { page, bounds } = target.anchor {
        return ws.update_in(cx, |ws, win, cx| {
            ReadingTab::open_evidence(ws, path, page, bounds, win, cx)
        })?;
    }
    let item = ws
        .update_in(cx, |ws, win, cx| {
            ws.open_abs_path(path.clone(), Default::default(), win, cx)
        })?
        .await?;
    let ed = item
        .downcast::<Editor>()
        .context("Expected a text editor")?;
    let opened = |ws: &Workspace, cx: &App| {
        ensure!(
            ws.active_item(cx)
                .is_some_and(|item| item.item_id() == ed.entity_id()),
            "{}",
            stale()
        );
        let entity = ed
            .read(cx)
            .buffer()
            .read(cx)
            .as_singleton()
            .context("Expected a file")?;
        let buffer = entity.read(cx);
        ensure!(
            buffer
                .file()
                .and_then(|file| file.as_local())
                .is_some_and(|file| file.abs_path(cx) == path),
            "{}",
            stale()
        );
        anyhow::Ok((
            (entity.entity_id(), buffer.version()),
            buffer.as_rope().clone(),
        ))
    };
    let (version, text) = ws.update(cx, |ws, cx| opened(ws, cx))??;
    let base = root.clone();
    let (report, at) = cx
        .background_spawn(async move {
            let at = target.offset(&base, &report, &text.to_string())?;
            anyhow::Ok((report, editor::MultiBufferOffset(at)))
        })
        .await?;
    ws.update_in(cx, |ws, win, cx| {
        current(ws, &report, cx)?;
        ensure!(opened(ws, cx)?.0 == version, "{}", stale());
        ed.update(cx, |ed, cx| {
            ed.change_selections(
                SelectionEffects::scroll(Autoscroll::center()),
                win,
                cx,
                |s| s.select_ranges(vec![at..at]),
            );
            win.focus(&ed.focus_handle(cx), cx);
        });
        reveal(ws, win, cx);
        anyhow::Ok(())
    })?
}

fn location(target: &Target) -> String {
    match target.anchor {
        Anchor::Text { line, column } => format!("{}:{line}:{column}", target.path),
        Anchor::Pdf {
            page: Some(page), ..
        } => {
            format!("{} · {} {page}", target.path, tr("Page", "ページ"))
        }
        Anchor::Pdf { page: None, .. } => target.path.clone(),
    }
}

fn state(value: &Value) -> &'static str {
    match value.as_str() {
        Some("consistent") => tr("Values match", "数値一致"),
        Some("candidate") => tr("Review value", "要確認"),
        Some("unverifiable") => tr("Unverifiable", "検証不能"),
        _ => "—",
    }
}

fn short(value: &Value) -> String {
    if value.is_number() {
        return value.to_string();
    }
    let Some(s) = value.as_str() else {
        return "—".to_owned();
    };
    let mut chars = s.chars().map(|c| if c.is_control() { ' ' } else { c });
    let mut text: String = chars.by_ref().take(240).collect();
    if chars.next().is_some() {
        text.push('…');
    }
    text
}

fn reason_label(reason: &Value) -> &'static str {
    match reason.as_str() {
        Some("claim_file_missing") => tr(
            "No matching source file",
            "該当する原稿ファイルがありません",
        ),
        Some("claim_missing") => tr(
            "Passage not found in static text",
            "本文に該当箇所がありません",
        ),
        Some("claim_ambiguous") => tr("Multiple matching passages", "本文の複数箇所が一致しました"),
        Some("claim_not_numeric") => tr("Select one quantity", "数値を1件だけ指定してください"),
        Some("claim_number_not_unique") => tr(
            "The selected number must occur exactly once",
            "指定した数値が抜粋内で一意に見つかりません",
        ),
        Some("qualitative_has_number") => tr(
            "Choose an excerpt without numbers",
            "数値を含まない箇所を指定してください",
        ),
        Some("table_unverifiable") => tr(
            "Check the static table, header rows and CSV dimensions",
            "表の固定セル、見出し行、CSV の行数と列数を確認してください",
        ),
        Some("anchor_missing") => tr("Missing label", "原稿にラベルがありません"),
        Some("anchor_ambiguous") => tr("Duplicate label", "ラベルが重複しています"),
        Some("anchor_not_numeric") => tr(
            "Expected a labelled decimal",
            "ラベルの直前に数値が必要です",
        ),
        Some("csv_missing") => tr("Missing table", "測定表がありません"),
        Some("csv_invalid") => tr("Cannot read table", "測定表を読み取れません"),
        Some("csv_cell_missing") => tr("Missing cell", "指定したセルがありません"),
        Some("csv_not_numeric") => tr("Expected a decimal", "セルが数値ではありません"),
        Some("pdf_missing") => tr("Missing PDF", "原典 PDF がありません"),
        Some("quote_not_in_pdf") => tr(
            "Excerpt not found on this page",
            "指定ページに抜粋が見つかりません",
        ),
        Some("pdf_no_text_layer") => tr(
            "No readable text on this page",
            "指定ページに文字層がありません",
        ),
        Some("pdf_page_missing") => tr("Page not found", "指定ページがありません"),
        Some("pdf_text_incomplete") => tr("Incomplete text layer", "文字情報が不完全です"),
        Some("pdf_unreadable") => tr("Could not verify the PDF", "原典 PDF を照合できません"),
        Some("pdf_worker_unavailable") => tr("PDF worker required", "PDF ワーカーが必要です"),
        Some("pdf_invalid") => tr("Invalid PDF", "原典 PDF の形式が不正です"),
        Some("pdf_unconfirmed") => tr("Confirm the PDF edition", "原典 PDF の版を確認してください"),
        Some("pdf_changed") => tr("PDF changed", "原典 PDF が変わりました"),
        Some("citation_missing") => tr(
            "Missing citation for this passage",
            "該当箇所に対応する引用がありません",
        ),
        Some("quote_value_missing") => tr(
            "Value absent from excerpt",
            "登録した抜粋に数値がありません",
        ),
        _ => tr("Check the evidence", "根拠を確認してください"),
    }
}

fn review_rows(report: &Value, mut emit: impl FnMut(String, Option<Target>)) {
    let findings = report["findings"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if let Some(changes) = report["comparison"].as_array() {
        if changes.is_empty() {
            emit(
                tr(
                    "No linked results to compare",
                    "比較できる根拠の登録がありません",
                )
                .to_owned(),
                None,
            );
        }
        for change in changes {
            let title = match change["change"].as_str() {
                Some("resolved") => tr("Resolved", "解消"),
                Some("new") => tr("New", "新規"),
                Some("continuing") => tr("Continuing", "継続"),
                Some("removed") => tr("Removed", "登録削除"),
                Some("unchanged") => tr("Unchanged", "変更なし"),
                _ => tr("Recheck", "再確認"),
            };
            // Historical reports never authorize jumps. A removed check opens
            // the comparison summary even if the old entry contained a path.
            let target = findings
                .iter()
                .find(|f| f["id"] == change["id"])
                .and_then(|item| Target::from_item(report, item));
            emit(
                format!(
                    "{title} · {} · {} → {}",
                    short(&change["id"]),
                    state(&change["before"]),
                    state(&change["after"])
                ),
                target,
            );
        }
    }
    for item in findings {
        let id = short(&item["id"]);
        let kind = if item["kind"] == "table" {
            tr("Table", "表")
        } else if item["kind"] == "qualitative" {
            tr("Qualitative claim", "定性的な主張")
        } else if item["kind"] == "citation" {
            tr("Citation", "引用")
        } else {
            tr("Measurement", "測定結果")
        };
        let target = Target::from_item(report, item);
        let at = target
            .as_ref()
            .map(location)
            .unwrap_or_else(|| short(&item["anchor"]));
        let reason = if item["state"] == "unverifiable" {
            format!(" · {}", reason_label(&item["reason"]))
        } else {
            String::new()
        };
        emit(
            if item["kind"] == "table" {
                format!(
                    "{} · {kind} {id} · {} {} · {at}{reason}",
                    state(&item["state"]),
                    tr("Mismatches", "不一致"),
                    short(&item["mismatchCount"])
                )
            } else if item["kind"] == "qualitative" {
                format!(
                    "{} · {kind} {id} · {at}{reason}",
                    if item["state"] == "consistent" {
                        tr("Located excerpt", "原典で位置を確認した抜粋")
                    } else {
                        state(&item["state"])
                    }
                )
            } else {
                format!(
                    "{} · {kind} {id} · {} {} · {} {} · {at}{reason}",
                    state(&item["state"]),
                    tr("Manuscript", "原稿"),
                    short(&item["observed"]),
                    tr("Reference", "照合値"),
                    short(&item["expected"])
                )
            },
            target,
        );
        let proof = &item["evidence"];
        let target = Target::from_item(report, proof);
        let at = target
            .as_ref()
            .map(location)
            .unwrap_or_else(|| short(&proof["path"]));
        let label = if matches!(item["kind"].as_str(), Some("citation" | "qualitative")) {
            format!(
                "{} · {at} · {} · {}",
                if proof["quoteStatus"] == "found" {
                    tr("Located excerpt", "原典で位置を確認した抜粋")
                } else {
                    tr("Recorded excerpt", "登録した抜粋")
                },
                short(&proof["cite"]),
                short(&proof["quote"])
            )
        } else {
            if item["kind"] == "table" && proof["row"].is_null() {
                format!("CSV · {at}")
            } else {
                format!(
                    "{} · {at} · {} {} · {} {}",
                    tr("CSV", "測定表"),
                    tr("Row", "行"),
                    proof["row"],
                    tr("Column", "列"),
                    proof["csvColumn"]
                )
            }
        };
        emit(format!("↳ {id} · {label}"), target);
    }
}

type Destination = (Option<Target>, Option<usize>);
fn rows(report: &Value) -> (Vec<String>, Vec<Destination>) {
    let status = match report["success"].as_bool() {
        Some(true) => tr("Compiled", "組版成功"),
        Some(false) => tr("Compilation failed", "組版失敗"),
        None => tr("Compilation unchecked", "組版未確認"),
    };
    let count = |key: &str| report[key].as_array().map_or(0, Vec::len);
    let mut labels = vec![format!(
        "{} · {} {} · {} {} · {} {}  ›  {}",
        status,
        tr("Diagnostics", "診断"),
        count("diagnostics"),
        tr("Citations", "引用"),
        count("citations"),
        tr("Headings", "見出し"),
        count("headings"),
        tr("Details", "詳細")
    )];
    let mut targets = vec![(None, None)];
    let diff = &report["diagnosticDiff"];
    if diff.is_object() {
        labels.push(if diff["comparable"] == true {
            format!(
                "{} +{}  −{}  ·  {} {}",
                tr("Diagnostics", "診断"),
                diff["added"],
                diff["removed"],
                tr("Continuing", "継続"),
                diff["continuing"]
            )
        } else {
            tr(
                "The checks or their coverage changed. Diagnostic counts cannot be compared.",
                "検査の条件や対象範囲が変わったため、診断件数を比較できません。",
            )
            .to_owned()
        });
        targets.push((None, None));
    }
    review_rows(report, |label, target| {
        labels.push(label);
        targets.push((target, None));
    });
    for (key, title) in [
        ("diagnostics", tr("Diagnostic", "診断")),
        ("unresolved", tr("Unresolved", "未解決")),
        ("citations", tr("Citation", "引用")),
        ("headings", tr("Heading", "見出し")),
    ] {
        for item in report[key].as_array().into_iter().flatten() {
            let title = match item["severity"].as_str() {
                Some("error") => tr("Error", "エラー"),
                Some("warning") => tr("Warning", "警告"),
                _ if item["kind"] == "ref" => tr("Possible citation", "引用候補"),
                _ => title,
            };
            let target = Target::from_item(report, item).or_else(|| Target::on_page(report, item));
            let page = item["page"]
                .as_u64()
                .filter(|_| item["origin"] == "vez-pdf" || key == "headings")
                .map(|p| p as usize);
            let location = if let Some(page) = item["page"].as_u64() {
                format!("{} {page} · ", tr("Page", "ページ"))
            } else {
                target
                    .as_ref()
                    .map(|t| format!("{} · ", location(t)))
                    .unwrap_or_default()
            };
            let value = item["message"]
                .as_str()
                .or_else(|| item["value"].as_str())
                .unwrap_or("");
            let snippet: String = value
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(256)
                .collect();
            labels.push(format!("{title} · {location}{snippet}"));
            targets.push((target, page));
        }
    }
    (labels, targets)
}

fn details(report: &Value) -> String {
    let settings = &report["conditions"];
    let system = if settings["system"] == true {
        tr("On", "使用する")
    } else {
        tr("Off", "使用しない")
    };
    let mut lines = vec![
        report["main"].as_str().unwrap_or_default().to_owned(),
        format!(
            "{}  {}",
            tr("Revision", "原稿の版"),
            report["revision"].as_str().unwrap_or_default()
        ),
        format!(
            "Tinymist  {}",
            settings["tinymist"]
                .as_str()
                .unwrap_or(tr("Not run", "未実行"))
        ),
        format!("{}  {system}", tr("System fonts", "システムフォント")),
        format!(
            "{}  {}",
            tr("Font paths", "フォントの検索先"),
            settings["fonts"]
        ),
        format!("{}  {}", tr("Inputs", "入力変数"), settings["inputs"]),
        format!("{}  {}", tr("Packages", "パッケージ"), settings["packages"]),
    ];
    if let Some(pages) = report["pages"].as_u64() {
        lines.push(format!("{}  {pages}", tr("Pages", "ページ数")));
    }
    for (field, title) in [
        ("structure", tr("Structure", "原稿の構成")),
        ("compile", tr("Compilation", "組版")),
        ("layout", tr("PDF layout", "PDF レイアウト")),
        ("pageMapping", tr("Page mapping", "ページの対応")),
        ("evidence", tr("Evidence", "根拠の確認")),
    ] {
        let status = match report["coverage"][field].as_str() {
            Some("checked") => tr("Checked", "検査済み"),
            Some("not_run") => tr("Not run", "未実行"),
            _ => tr("Unverifiable", "検証不能"),
        };
        lines.push(format!("{title}  {status}"));
    }
    review_rows(report, |label, _| lines.push(label));
    for item in report["diagnostics"].as_array().into_iter().flatten() {
        let page = item["page"]
            .as_u64()
            .map(|page| format!("{} {page} · ", tr("Page", "ページ")))
            .unwrap_or_default();
        lines.push(format!(
            "{page}{} · {}  {}",
            item["origin"].as_str().unwrap_or_default(),
            item["severity"].as_str().unwrap_or_default(),
            item["message"].as_str().unwrap_or_default()
        ));
    }
    lines.join("\n")
}
