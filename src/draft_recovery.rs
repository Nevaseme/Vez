// SPDX-License-Identifier: GPL-3.0-or-later
//! Manual snapshots and opt-in recovery for the current session.
use super::*;

// Explicitly enabled for a single open document. No per-keystroke observer.
#[derive(Default)]
struct DraftTimers(std::collections::BTreeMap<PathBuf, Task<()>>);
impl gpui::Global for DraftTimers {}
pub(super) fn draft_timer(
    enabled: bool,
    buffer: Entity<Buffer>,
    path: PathBuf,
    cx: &mut Context<Workspace>,
) {
    if cx.try_global::<DraftTimers>().is_none() {
        cx.set_global(DraftTimers::default());
    }
    cx.global_mut::<DraftTimers>()
        .0
        .retain(|key, task| key != &path && !task.is_ready());
    if !enabled {
        return;
    }
    let buffer = buffer.downgrade();
    let file = path.clone();
    let task = cx.spawn(async move |ws, cx| {
        let mut last = None;
        loop {
            cx.background_executor()
                .timer(Duration::from_secs(60))
                .await;
            let Ok(Some((version, text))) = ws.update(cx, |ws, cx| {
                let b = buffer.upgrade()?;
                let value = b.read(cx);
                let version = value.version();
                if value.file()?.as_local()?.abs_path(cx) != file || value.len() > 8 * 1024 * 1024 {
                    return None;
                }
                let next = (value.is_dirty() && last.as_ref() != Some(&version))
                    .then(|| value.as_rope().clone());
                if next.is_some() {
                    workspace_root(ws.project(), &file, cx).ok()?;
                }
                Some((version, next))
            }) else {
                break;
            };
            if let Some(text) = text {
                let path = file.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let dir = writing_files::history_dir(&writing_data()?, &path);
                        writing_files::save(&dir, &text.to_string())
                    })
                    .await;
                match result {
                    Ok(_) => last = Some(version),
                    Err(e) => {
                        ws.update(cx, |ws, cx| ws.show_error(e, cx)).ok();
                        break;
                    }
                }
            }
        }
    });
    cx.global_mut::<DraftTimers>().0.insert(path, task);
}

pub(super) fn writing_data() -> Result<PathBuf> {
    #[cfg(windows)]
    let data =
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("Missing user data directory")?)
            .join("ZedTypst");
    #[cfg(not(windows))]
    let data = paths::data_dir().join("vez");
    Ok(data)
}

pub(super) async fn recover_draft(
    mut data: Value,
    ws: &WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<Value> {
    let ja = ui::vez_i18n::enabled();
    let file = PathBuf::from(data["file"].as_str().context("Missing document")?);
    let Value::String(text) = data["text"].take() else {
        anyhow::bail!("Missing text")
    };
    let dir = writing_files::history_dir(&writing_data()?, &file);
    let folder = dir.clone();
    let (paths, labels) = cx
        .background_spawn(async move {
            let paths = writing_files::drafts(&folder)?;
            let mut labels: Vec<String> = if ja {
                [
                    "下書きを保存",
                    "保存済みの原稿と比較",
                    "このセッション中は60秒ごとに下書きを保存",
                    "下書きの自動保存を停止",
                ]
            } else {
                [
                    "Save a local draft",
                    "Compare with the saved file",
                    "Save a draft every 60 seconds for this session",
                    "Stop saving drafts automatically",
                ]
            }
            .into_iter()
            .map(str::to_owned)
            .collect();
            for (i, path) in paths.iter().enumerate() {
                let time: chrono::DateTime<chrono::Utc> = path.metadata()?.modified()?.into();
                labels.push(format!(
                    "{}  {} UTC  #{}",
                    if ja { "復元" } else { "Restore" },
                    time.format("%Y-%m-%d %H:%M:%S"),
                    i + 1
                ));
            }
            anyhow::Ok((paths, labels))
        })
        .await?;
    let title = if ja {
        "このPCの下書き"
    } else {
        "Local drafts"
    };
    let answer = ws.update_in(cx, |ws, win, cx| {
        writing_picker::pick(ws, win, cx, title, labels)
    })?;
    let Ok(Some(index)) = answer.recv().await else {
        return Ok(Value::Null);
    };
    match index {
        0 | 2 => {
            cx.background_spawn(async move { writing_files::save(&dir, &text) })
                .await?;
            return Ok(if index == 0 {
                Value::Null
            } else {
                json!({"autosave":true})
            });
        }
        3 => return Ok(json!({"autosave":false})),
        _ => {}
    }
    let next = if index == 1 {
        file
    } else {
        paths[index - 4].clone()
    };
    let (current, next, changes) = cx
        .background_spawn(async move {
            let other = writing_files::read(&next)?;
            let changes = (text != other).then(|| writing_files::diff(&text, &other, ja));
            anyhow::Ok((text, other, changes))
        })
        .await?;
    let Some(changes) = changes else {
        cx.update(|win, cx| {
            drop(win.prompt(
                gpui::PromptLevel::Info,
                if ja {
                    "原稿に差分はありません。"
                } else {
                    "No differences."
                },
                None,
                &["OK"],
                cx,
            ));
        })?;
        return Ok(Value::Null);
    };
    let (confirm, decision) = smol::channel::bounded(1);
    report_ui::show(ws, "draft", changes, Some(confirm), cx)?;
    if decision.recv().await.is_err() {
        return Ok(Value::Null);
    }
    let end = current.len();
    cx.background_spawn(async move { writing_files::save(&dir, &current) })
        .await?;
    let mut reply = json!({"start":0,"end":end});
    reply["text"] = Value::String(next);
    Ok(reply)
}
