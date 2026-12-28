// SPDX-License-Identifier: GPL-3.0-or-later
//! The editor owns the controls. The installed helper owns every mutation.
use super::*;
use gpui::{Global, PromptLevel};
use std::{path::Path, sync::atomic::AtomicBool};
use ui::{Checkbox, TintColor, ToggleState, Tooltip};
use workspace::MultiWorkspace;

actions!(
    zed_typst,
    [
        /// Check for a verified Zed Typst update.
        CheckForUpdates,
        /// Restart with the prepared release.
        RestartToUpdate,
        /// Restore the original Zed executable and choose which settings to keep.
        RestoreOfficialZed
    ]
);

static HANDOFF: AtomicBool = AtomicBool::new(false);

pub(super) fn handoff() -> bool {
    HANDOFF.load(Ordering::Acquire)
}

const HOME: &str = "https://github.com/Nevaseme/zed-typst";
const SETUP: &str =
    "https://github.com/Nevaseme/zed-typst/releases/latest/download/Zed-Typst-Setup.exe";

struct Installation {
    root: PathBuf,
    helper: PathBuf,
    running: String,
    version: String,
    integrated: bool,
    state: Value,
    japanese: bool,
    can_import: bool,
    checked: String,
    working: bool,
    checking: bool,
    feedback: Option<Instant>,
    notice: String,
    error: bool,
    history: Option<(usize, Value)>,
}

impl Global for Installation {}

fn read(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn version(slot: &Value) -> String {
    slot["managerVersion"]
        .as_str()
        .unwrap_or_default()
        .split('.')
        .take(3)
        .collect::<Vec<_>>()
        .join(".")
}

impl Installation {
    fn active(&self) -> &Value {
        &self.state[if self.state["usePrevious"] == true {
            "previous"
        } else {
            "current"
        }]
    }

    fn ready(&self) -> bool {
        self.state["tabs"] == true
            && self.active()["directory"]
                .as_str()
                .is_some_and(|id| id != self.running)
    }

    fn t(&self, en: &'static str, ja: &'static str) -> &'static str {
        if self.japanese { ja } else { en }
    }

    fn restart_button(&self, id: &'static str) -> Button {
        Button::new(id, self.t("Restart to Update", "再起動して更新"))
            .style(ButtonStyle::Tinted(TintColor::Accent))
            .start_icon(
                Icon::new(IconName::RotateCw)
                    .size(IconSize::Small)
                    .color(Color::Accent),
            )
            .tooltip(|_, cx| {
                let i = cx.global::<Installation>();
                let target = version(i.active());
                let text = if target.is_empty() {
                    i.t("Restart Zed Typst", "Zed Typst を再起動").to_owned()
                } else if i.japanese {
                    format!("Zed Typst {target} で再起動")
                } else {
                    format!("Restart with Zed Typst {target}")
                };
                Tooltip::simple(text, cx)
            })
            .on_click(|_, w, cx| after_exit("restart", w, cx))
    }

    fn refresh(&mut self) {
        if let Some(state) = read(&self.root.join("state.json")) {
            self.state = state;
        }
        self.japanese =
            std::fs::read_to_string(self.root.join("language")).is_ok_and(|s| s.trim() == "ja");
        self.checked = std::fs::metadata(self.root.join("checked"))
            .and_then(|m| m.modified())
            .ok()
            .map(|t| {
                chrono::DateTime::<chrono::Local>::from(t)
                    .format("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_default();
    }
}

pub(crate) fn about(cx: &App) -> Option<SharedString> {
    let i = cx.try_global::<Installation>()?;
    Some(format!("Zed Typst {}", i.version).into())
}

pub(super) fn init(root: &Path, helper: &Path, slot: &Path, integrated: bool, cx: &mut App) {
    let running = slot.file_name().unwrap().to_string_lossy().into_owned();
    let mut app = Installation {
        root: root.into(),
        helper: helper.into(),
        running,
        version: String::new(),
        integrated,
        state: Value::Null,
        japanese: false,
        checked: String::new(),
        can_import: integrated
            && read(&root.join("integration.json"))
                .is_some_and(|v| v["profile"].as_str().unwrap_or("").is_empty()),
        working: false,
        checking: false,
        feedback: None,
        notice: String::new(),
        error: false,
        history: None,
    };
    app.refresh();
    if let Some(slot) = ["current", "previous"]
        .into_iter()
        .map(|k| &app.state[k])
        .find(|s| s["directory"].as_str() == Some(&app.running))
    {
        app.version = version(slot);
    }
    cx.set_global(app);
    cx.set_global(settings_ui::typst_features::Installation(controls));
    cx.set_global(auto_update::ManagedUpdates { check, title });
    cx.observe_new(move |workspace: &mut Workspace, _, _| {
        workspace.register_action(|_, _: &CheckForUpdates, w, cx| check(w, cx));
        workspace.register_action(|_, _: &RestartToUpdate, w, cx| {
            if cx.global::<Installation>().ready() {
                after_exit("restart", w, cx)
            } else {
                check(w, cx)
            }
        });
        if integrated {
            workspace
                .register_action(|_, _: &RestoreOfficialZed, w, cx| after_exit("official", w, cx));
        }
    })
    .detach();
}

fn check(window: &mut Window, cx: &mut App) {
    let i = cx.global_mut::<Installation>();
    if i.working {
        if i.checking {
            i.feedback = Some(Instant::now());
            i.notice = i.t("Checking for updates…", "更新を確認中…").into();
            cx.refresh_windows();
        }
        return;
    }
    if i.ready() {
        return after_exit("restart", window, cx);
    }
    if i.state["usePrevious"] == true || i.state["auto"] == false {
        confirm(
            "update",
            i.t(
                "Download and use the latest release? Automatic updates will stay paused.",
                "最新版に更新しますか？ 自動更新は停止したままです。",
            ),
            window,
            cx,
        );
    } else {
        run("update", cx);
    }
}

pub(super) fn automatic(cx: &mut App) -> Option<Task<()>> {
    let i = cx.global::<Installation>();
    if i.state["tabs"] != true || i.state["auto"] != true || i.ready() {
        return None;
    }
    start("auto".into(), cx)
}

fn run(command: impl Into<String>, cx: &mut App) {
    if let Some(job) = start(command.into(), cx) {
        job.detach()
    }
}

fn start(command: String, cx: &mut App) -> Option<Task<()>> {
    let i = cx.global_mut::<Installation>();
    if i.working {
        return None;
    }
    let manual = command != "auto";
    i.working = true;
    i.checking = matches!(command.as_str(), "auto" | "update");
    i.feedback = (manual && i.checking).then(Instant::now);
    let progress =
        command.starts_with("select-") || matches!(command.as_str(), "update" | "repair");
    i.error = false;
    let root = i.root.clone();
    let helper = i.helper.clone();
    let page = command
        .strip_prefix("versions ")
        .and_then(|s| s.parse::<usize>().ok());
    if manual {
        i.notice = if page.is_some() {
            i.t("Loading versions…", "バージョンを取得中…")
        } else if command == "update" {
            i.t("Checking for updates…", "更新を確認中…")
        } else {
            i.t("Working…", "処理中…")
        }
        .into();
        cx.refresh_windows();
    }
    Some(cx.spawn(async move |cx| {
        // Only manual downloads have a progress indicator. Dropping this
        // task stops the timer as soon as the worker returns.
        let progress = progress.then(|| {
            let path = root.join("progress.json");
            cx.spawn(async move |cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                    let path = path.clone();
                    let Some(note) = cx
                        .background_executor()
                        .spawn(async move { read(&path) })
                        .await
                    else {
                        continue;
                    };
                    if let (Some(n @ 1..=99), Some(text)) =
                        (note["percent"].as_u64(), note["text"].as_str())
                    {
                        let status = format!("{text}  {n}%");
                        cx.update(|cx| {
                            let i = cx.global_mut::<Installation>();
                            if i.notice != status {
                                i.notice = status;
                                cx.refresh_windows();
                            }
                        });
                    }
                }
            })
        });
        let result = cx
            .background_executor()
            .spawn(async move {
                let mut child = util::command::new_command(helper);
                child.current_dir(&root);
                if let Some(page) = page {
                    child.arg("--versions").arg(page.to_string());
                } else {
                    child.arg(format!("--{command}"));
                }
                let output = child.output().await;
                let note = read(&root.join("progress.json")).unwrap_or_default();
                (command, output, note)
            })
            .await;
        drop(progress);
        cx.update(|cx| {
            let i = cx.global_mut::<Installation>();
            let (command, output, note) = result;
            i.refresh();
            i.working = false;
            i.checking = false;
            let code = output.ok().map(|out| (out.status.code(), out.stdout));
            i.error = true;
            i.notice = match code {
                Some((Some(0), bytes)) => {
                    i.error = false;
                    if let Some(page) = page {
                        match serde_json::from_slice::<Value>(&bytes) {
                            Ok(data) if data["items"].is_array() => {
                                i.history = Some((page, data));
                                String::new()
                            }
                            _ => {
                                i.error = true;
                                i.t("Cannot read version list.", "バージョンを読み取れません。")
                                    .into()
                            }
                        }
                    } else if i.ready() {
                        i.history = None;
                        format!(
                            "{} {} ",
                            i.t("Ready to restart", "再起動で適用"),
                            version(i.active())
                        )
                    } else if !manual || command == "language" {
                        String::new()
                    } else {
                        note["text"].as_str().unwrap_or_default().to_owned()
                    }
                }
                Some((Some(20), _)) => i
                    .t(
                        "An update is already running.",
                        "別の更新処理が進行中です。",
                    )
                    .into(),
                None => i
                    .t(
                        "Run Setup to repair Zed Typst.",
                        "Setup から修復してください。",
                    )
                    .into(),
                _ => note["text"]
                    .as_str()
                    .unwrap_or(i.t("Operation failed.", "処理に失敗しました。"))
                    .to_owned(),
            };
            let resumed = command == "resume" && !i.error;
            if let Some(stamp) = i.feedback
                && !i.ready()
                && !i.error
            {
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(Duration::from_secs(4)).await;
                    cx.update(|cx| {
                        let i = cx.global_mut::<Installation>();
                        if i.feedback == Some(stamp) {
                            i.feedback = None;
                            cx.refresh_windows();
                        }
                    });
                })
                .detach();
            }
            if resumed && let Some(job) = automatic(cx) {
                job.detach();
            }
            cx.refresh_windows();
        });
    }))
}

fn confirm(command: impl Into<String>, question: &str, window: &mut Window, cx: &mut App) {
    let i = cx.global::<Installation>();
    let answer = window.prompt(
        PromptLevel::Info,
        question,
        None,
        &[i.t("Continue", "続ける"), i.t("Cancel", "キャンセル")],
        cx,
    );
    let command = command.into();
    cx.spawn(async move |cx| {
        if answer.await.ok() == Some(0) {
            cx.update(|cx| run(command, cx));
        }
    })
    .detach();
}

fn after_exit(op: &'static str, window: &mut Window, cx: &mut App) {
    let i = cx.global::<Installation>();
    if i.working || handoff() {
        return;
    }
    let message = match op {
        "official" => i.t(
            "Close Zed Typst and restore official Zed? You can choose which settings to keep.",
            "Zed Typst を閉じて公式 Zed に戻しますか？ 続けて設定を引き継ぐか選べます。",
        ),
        "integrate" => i.t(
            "Close Zed Typst and select the official Zed to replace?",
            "Zed Typst を閉じて置き換える公式 Zed を選びますか？",
        ),
        "import-profile" => i.t(
            "Restart with a copy of your Zed settings and extensions? Your current profile is kept separately.",
            "公式 Zed の設定と拡張機能を取り込んで再起動しますか？ 現在の設定は別に残ります。",
        ),
        _ => i.t("Restart Zed Typst to apply the update?", "Zed Typst を再起動して更新しますか？"),
    };
    if !i.helper.is_file() {
        drop(window.prompt(
            PromptLevel::Warning,
            i.t(
                "Run Setup to repair Zed Typst.",
                "Setup から修復してください。",
            ),
            None,
            &["OK"],
            cx,
        ));
        return;
    }
    let tool = i.helper.clone();
    let root = i.root.clone();
    let response = window.prompt(
        PromptLevel::Info,
        message,
        None,
        &[i.t("Continue", "続ける"), i.t("Cancel", "キャンセル")],
        cx,
    );
    cx.spawn(async move |cx| {
        if response.await.ok() != Some(0) {
            return;
        }
        let windows = cx.update(|cx| {
            cx.windows()
                .into_iter()
                .filter_map(|w| w.downcast::<MultiWorkspace>())
                .collect::<Vec<_>>()
        });
        if !workspace::prepare_windows_to_quit(&windows, cx).await {
            return;
        }
        cx.update(|cx| {
            if handoff() || cx.global::<Installation>().working {
                return;
            }
            match util::command::new_command(tool)
                .current_dir(root)
                .arg("--after-exit")
                .arg(std::process::id().to_string())
                .arg(op)
                .spawn()
            {
                Ok(_) => {
                    HANDOFF.store(true, Ordering::Release);
                    cx.quit();
                }
                Err(err) => {
                    let i = cx.global_mut::<Installation>();
                    i.error = true;
                    i.notice = err.to_string();
                    cx.refresh_windows();
                }
            }
        });
    })
    .detach();
}

fn title(cx: &mut App) -> AnyElement {
    let i = cx.global::<Installation>();
    if i.checking && i.feedback.is_some() {
        return ui::UpdateButton::new(
            IconName::LoadCircle,
            i.t("Checking for Updates…", "更新を確認中…"),
        )
        .icon_animate(true)
        .disabled(true)
        .into_any_element();
    }
    if i.ready() && !i.working {
        return i
            .restart_button("typst-restart")
            .label_size(LabelSize::Small)
            .into_any_element();
    }
    if i.feedback.is_some() {
        if i.error {
            return ui::UpdateButton::errored(i.notice.clone())
                .on_click(|_, w, cx| check(w, cx))
                .on_dismiss(|_, _, cx| {
                    cx.global_mut::<Installation>().feedback = None;
                    cx.refresh_windows();
                })
                .into_any_element();
        }
        return ui::UpdateButton::up_to_date().into_any_element();
    }
    gpui::Empty.into_any_element()
}

fn controls(cx: &mut App) -> AnyElement {
    let i = cx.global::<Installation>();
    let busy = i.working;
    let ready = i.ready();
    let t = |en, ja| i.t(en, ja);
    let status = if i.notice.is_empty() && !i.checked.is_empty() {
        format!("{}  {}", t("Last checked", "前回の確認"), i.checked)
    } else {
        i.notice.clone()
    };
    let update_button = if ready {
        i.restart_button("typst-update")
    } else {
        Button::new("typst-update", t("Check for Updates", "更新を確認"))
            .style(ButtonStyle::Filled)
            .on_click(|_, w, cx| check(w, cx))
    };
    let enabled = i.state["auto"] == true;
    let active = i.state["tabs"] == true;
    let prev = if i.state["usePrevious"] == true {
        "current"
    } else {
        "previous"
    };
    let previous = &i.state[prev];
    let can_switch = previous["tag"].is_string() && previous["tag"] != i.active()["tag"];
    let select_message = t(
        "Switch versions and pause automatic updates?",
        "版を切り替え、自動更新を一時停止しますか？",
    );
    let mut panel = v_flex()
        .w_full()
        .gap_2()
        .child(
            h_flex()
                .flex_wrap()
                .justify_between()
                .gap_2()
                .child(Label::new(format!("Zed Typst {}", i.version)))
                .child(update_button.disabled(busy || !active)),
        )
        .when(!status.is_empty(), |p| {
            p.child(Label::new(status).size(LabelSize::Small).color(if i.error {
                Color::Error
            } else {
                Color::Muted
            }))
        })
        .child(
            Checkbox::new(
                "typst-auto",
                if enabled && active {
                    ToggleState::Selected
                } else {
                    ToggleState::Unselected
                },
            )
            .label(t("Automatic updates", "自動更新"))
            .disabled(busy || !active)
            .on_click(move |_, _, cx| run(if enabled { "pause" } else { "resume" }, cx)),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .child(
                    Button::new("typst-versions", t("Choose version…", "バージョンを選択…"))
                        .disabled(busy || ready)
                        .on_click(|_, _, cx| {
                            if cx.global_mut::<Installation>().history.take().is_some() {
                                cx.refresh_windows()
                            } else {
                                run("versions 1", cx)
                            }
                        }),
                )
                .when(can_switch, |p| {
                    p.child(
                        Button::new(
                            "typst-previous",
                            format!("{} {}", t("Switch to", "切り替え先"), version(previous)),
                        )
                        .disabled(busy || ready)
                        .on_click(move |_, w, cx| confirm("rollback", select_message, w, cx)),
                    )
                })
                .child(
                    Button::new("typst-releases", t("Release notes", "リリース情報"))
                        .on_click(|_, _, cx| cx.open_url(&format!("{HOME}/releases/latest"))),
                ),
        );
    if let Some((page, data)) = &i.history {
        let page = *page;
        let mut list = v_flex().gap_1();
        for (index, item) in data["items"].as_array().into_iter().flatten().enumerate() {
            let (Some(label), Some(tag)) = (item["label"].as_str(), item["tag"].as_str()) else {
                continue;
            };
            let command = format!("select-{tag}");
            list = list.child(
                Button::new(("release", index), label.to_owned())
                    .disabled(busy || i.active()["tag"] == tag)
                    .on_click(move |_, w, cx| confirm(command.clone(), select_message, w, cx)),
            );
        }
        panel = panel.child(
            list.child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("older-page", t("Previous", "前へ"))
                            .disabled(busy || page == 1)
                            .on_click(move |_, _, cx| {
                                run(format!("versions {}", page.saturating_sub(1)), cx)
                            }),
                    )
                    .child(Label::new(page.to_string()))
                    .child(
                        Button::new("newer-page", t("Next", "次へ"))
                            .disabled(busy || data["more"] != true)
                            .on_click(move |_, _, cx| run(format!("versions {}", page + 1), cx)),
                    ),
            ),
        );
    }
    let folder = i.helper.parent().unwrap_or(&i.root).to_path_buf();
    let log = i.root.join("manager.log");
    let help = if i.japanese {
        format!("{HOME}/blob/main/README.ja.md")
    } else {
        format!("{HOME}#readme")
    };
    let action = if i.integrated {
        "official"
    } else {
        "integrate"
    };
    let switch_message = t(
        "Use official Zed for this shortcut? To switch back, open Setup or choose Modify in Windows Installed apps.",
        "このショートカットで公式 Zed を開きますか？ Setup または Windows の「インストールされているアプリ」から「変更」で元に戻せます。",
    );
    let repair_message = t(
        "Repair with the latest release? Your documents and settings will be kept.",
        "最新版で修復しますか？ 原稿と設定は残ります。",
    );
    let target = if i.integrated {
        t("Restore official Zed…", "公式 Zed に戻す…")
    } else {
        t("Replace existing Zed…", "既存の Zed に導入…")
    };
    let installation = h_flex()
        .flex_wrap()
        .gap_2()
        .child(
            Button::new("typst-integration", target)
                .disabled(busy)
                .on_click(move |_, w, cx| after_exit(action, w, cx)),
        )
        .when(i.can_import, |p| {
            p.child(
                Button::new(
                    "import-profile",
                    t("Import Zed settings…", "公式 Zed の設定を取り込む…"),
                )
                .disabled(busy || ready)
                .on_click(|_, w, cx| after_exit("import-profile", w, cx)),
            )
        })
        .when(!i.integrated, |p| {
            let label = if active {
                t("Open official Zed by default…", "起動先を公式 Zed に変更…")
            } else {
                t("Use Zed Typst", "起動先を戻す")
            };
            p.child(
                Button::new("typst-default", label)
                    .disabled(busy || ready)
                    .on_click(move |_, w, cx| {
                        if active {
                            confirm("official", switch_message, w, cx)
                        } else {
                            run("tabs", cx)
                        }
                    }),
            )
        })
        .child(
            Button::new(
                "typst-shortcut",
                t("Create desktop shortcut", "デスクトップに作成"),
            )
            .disabled(busy)
            .on_click(|_, _, cx| run("shortcut", cx)),
        )
        .child(
            Button::new("typst-repair", t("Repair…", "修復…"))
                .disabled(busy || ready)
                .on_click(move |_, w, cx| confirm("repair", repair_message, w, cx)),
        );
    let links = h_flex()
        .flex_wrap()
        .gap_2()
        .child(
            Button::new("typst-help", t("Help", "使い方"))
                .on_click(move |_, _, cx| cx.open_url(&help)),
        )
        .child(
            Button::new("typst-folder", t("Install folder", "インストール先"))
                .on_click(move |_, _, cx| cx.open_with_system(&folder)),
        )
        .child(
            Button::new("typst-log", t("Update log", "更新ログ")).on_click(move |_, _, cx| {
                cx.open_with_system(if log.exists() {
                    &log
                } else {
                    log.parent().unwrap()
                });
            }),
        )
        .child(
            Button::new("typst-language", t("日本語", "English"))
                .disabled(busy)
                .on_click(|_, _, cx| run("language", cx)),
        )
        .when(i.error, |p| {
            p.child(
                Button::new("typst-setup", t("Download Setup", "Setup をダウンロード"))
                    .on_click(|_, _, cx| cx.open_url(SETUP)),
            )
        });
    panel
        .child(Label::new(t("Installation", "インストール")))
        .child(installation)
        .child(links)
        .into_any_element()
}
