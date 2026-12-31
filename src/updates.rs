// SPDX-License-Identifier: GPL-3.0-or-later
//! The editor owns the controls. The installed helper owns every mutation.
use super::*;
use gpui::{Global, PromptLevel};
use std::{path::Path, sync::atomic::AtomicBool};
use ui::{ButtonLike, Checkbox, ToggleState, Tooltip};
use workspace::MultiWorkspace;

actions!(
    vez,
    [
        /// Check for a verified Vez update.
        #[action(deprecated_aliases = ["zed_typst::CheckForUpdates"])]
        CheckForUpdates,
        /// Restart with the prepared release.
        #[action(deprecated_aliases = ["zed_typst::RestartToUpdate"])]
        RestartToUpdate,
        /// Restore the original Zed executable and choose which settings to keep.
        #[action(deprecated_aliases = ["zed_typst::RestoreOfficialZed"])]
        RestoreOfficialZed
    ]
);

static HANDOFF: AtomicBool = AtomicBool::new(false);

// One timer per editor process, never one per window or preview. Only a
// managed installation can opt in. The updater rechecks consent and the lock.
pub(super) fn schedule_updates(cx: &mut App) {
    let integrated = preview_platform::integrated_slot();
    if integrated.is_none()
        && std::env::var_os("ZED_TYPST_MANAGED").as_deref() != Some(std::ffi::OsStr::new("1"))
    {
        return;
    }
    let (Ok(exe), Some(local)) = (std::env::current_exe(), std::env::var_os("LOCALAPPDATA")) else {
        return;
    };
    let root = PathBuf::from(local).join("ZedTypst");
    let programs = preview_platform::program_dir(&root);
    let Some(slot) = integrated
        .as_deref()
        .or_else(|| exe.parent().and_then(|p| p.parent()))
    else {
        return;
    };
    if !slot.parent().is_some_and(|p| {
        p.as_os_str()
            .eq_ignore_ascii_case(programs.join("versions").as_os_str())
    }) || !slot
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return;
    }
    let manager = programs.join("Zed-Typst-Manager.exe");
    init(&root, &manager, slot, integrated.is_some(), cx);
    if integrated.is_some() {
        let path = manager.clone();
        let base = root.clone();
        cx.on_app_quit(move |_| {
            let base = base.clone();
            let path = path.clone();
            async move {
                if base.join("pending").is_file() && !handoff() {
                    util::command::new_command(path)
                        .current_dir(base)
                        .arg("--finish")
                        .spawn()
                        .log_err();
                }
            }
        })
        .detach();
    }
    cx.spawn(async move |cx| {
        let mut first = true;
        loop {
            let base = root.clone();
            let delay = cx
                .background_executor()
                .spawn(async move { update_schedule::delay(&base, first) })
                .await;
            first = false;
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            if !manager.is_file() {
                break;
            }
            if let Some(task) = cx.update(automatic) {
                task.await;
            }
        }
    })
    .detach();
}

fn handoff() -> bool {
    HANDOFF.load(Ordering::Acquire)
}

const SETUP: &str = "https://github.com/Nevaseme/Vez/releases/latest/download/Vez-Setup.exe";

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
    progress: Option<u8>,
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
    update_schedule::release_label(slot["managerVersion"].as_str().unwrap_or_default())
}

impl Installation {
    fn active(&self) -> &Value {
        &self.state[if self.state["usePrevious"] == true {
            "previous"
        } else {
            "current"
        }]
    }

    fn available(&self) -> bool {
        self.state["tabs"] == true
            && self.state["availableTag"]
                .as_str()
                .is_some_and(|t| !t.is_empty() && Some(t) != self.active()["tag"].as_str())
    }

    fn ready(&self) -> bool {
        self.state["tabs"] == true
            && self.active()["directory"]
                .as_str()
                .is_some_and(|id| id != self.running)
    }

    fn t(&self, en: &'static str, ja: &'static str) -> &'static str {
        if self.japanese || ui::vez_i18n::enabled() {
            ja
        } else {
            en
        }
    }

    fn restart_detail(&self) -> String {
        if self.available() {
            return format!(
                "{} → {}",
                self.version,
                self.state["availableLabel"].as_str().unwrap_or_default()
            );
        }
        let target = version(self.active());
        if target.is_empty() || target == self.version {
            self.t(
                "Restart Vez to apply the update.",
                "再起動すると更新が反映されます。",
            )
            .to_owned()
        } else {
            format!("{} → {target}", self.version)
        }
    }

    fn restart_button(&self, id: &'static str, compact: bool, cx: &App) -> AnyElement {
        // VS Code 2026 Dark / Light primary button colors. Keep the GPUI button's
        // hit target, screen-reader label and tooltip even for the short title.
        let (background, hover) = if cx.theme().appearance().is_light() {
            (0x0069cc, 0x0063c1)
        } else {
            (0x297aa0, 0x2b7da3)
        };
        let action = if self.available() {
            self.t("Download Update", "更新をダウンロード")
        } else {
            self.t("Restart to Update", "再起動して更新")
        };
        let label = if compact {
            self.t("Update", "更新")
        } else {
            action
        };
        let size = if compact {
            ButtonSize::Default
        } else {
            ButtonSize::Medium
        };
        let button = ButtonLike::new("apply-vez-update")
            .size(ButtonSize::Medium)
            .height(size.rems().into())
            .style(ButtonStyle::Transparent)
            .aria_label(action)
            .aria_description(self.restart_detail())
            .child(
                Label::new(label)
                    .size(LabelSize::Small)
                    .color(Color::Custom(gpui::rgb(0xffffff).into())),
            )
            .tooltip(move |_, cx| {
                let detail = cx.global::<Installation>().restart_detail();
                Tooltip::with_meta(action, None, detail, cx)
            })
            .disabled(self.working)
            .on_click(|_, w, cx| {
                if cx.global::<Installation>().available() {
                    run("update", cx);
                } else {
                    after_exit("restart", w, cx);
                }
            });
        h_flex()
            .id(id)
            .flex_none()
            .rounded_sm()
            .bg(gpui::rgb(background))
            .when(!self.working, |el| {
                el.hover(move |style| style.bg(gpui::rgb(hover)))
            })
            .when(self.working, |el| el.opacity(0.6))
            .child(button)
            .into_any_element()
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
    Some(i.version.clone().into())
}

fn init(root: &Path, helper: &Path, slot: &Path, integrated: bool, cx: &mut App) {
    let running = slot.file_name().unwrap().to_string_lossy().into_owned();
    let mut app = Installation {
        root: root.into(),
        helper: helper.into(),
        running,
        version: "Vez".into(),
        integrated,
        state: Value::Null,
        japanese: false,
        checked: String::new(),
        can_import: integrated
            && read(&root.join("integration.json"))
                .is_some_and(|v| v["profile"].as_str().unwrap_or("").is_empty()),
        working: false,
        checking: false,
        progress: None,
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
        if app.version.is_empty() {
            app.version = "Vez".into();
        }
    }
    cx.set_global(app);
    cx.set_global(settings_ui::typst_features::Installation(controls));
    cx.set_global(auto_update::ManagedUpdates { check, title, about });
    cx.observe_new(move |workspace: &mut Workspace, _, _| {
        workspace.register_action(|_, _: &CheckForUpdates, w, cx| check(w, cx));
        workspace.register_action(|_, _: &RestartToUpdate, w, cx| {
            if cx.global::<Installation>().available() {
                run("update", cx);
            } else if cx.global::<Installation>().ready() {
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

fn check(_window: &mut Window, cx: &mut App) {
    let i = cx.global_mut::<Installation>();
    if i.working {
        if i.checking {
            i.feedback = Some(Instant::now());
            i.notice = i.t("Checking for updates…", "更新を確認中…").into();
            cx.refresh_windows();
        }
        return;
    }
    // A manual check always asks the feed, even with a staged release.
    run("probe", cx);
}

fn automatic(cx: &mut App) -> Option<Task<()>> {
    let i = cx.global::<Installation>();
    if i.state["tabs"] != true {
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
    i.checking = matches!(command.as_str(), "auto" | "probe" | "update");
    i.progress = None;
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
        } else if matches!(command.as_str(), "probe" | "update") {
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
                        let status = if n == 2 {
                            text.to_owned()
                        } else {
                            format!("{text}  {n}%")
                        };
                        cx.update(|cx| {
                            let i = cx.global_mut::<Installation>();
                            if i.notice != status {
                                // The helper reports 2 for the initial check, 4–85 for
                                // transfers and 86–99 while verifying and preparing.
                                if i.checking && (n >= 4 || i.progress.is_some()) {
                                    i.progress = Some(n as u8);
                                }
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
            i.progress = None;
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
                    } else if i.available() || i.ready() {
                        i.history = None;
                        i.restart_detail()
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
                    .t("Run Setup to repair Vez.", "Setup から修復してください。")
                    .into(),
                _ => note["text"]
                    .as_str()
                    .unwrap_or(i.t("Operation failed.", "処理に失敗しました。"))
                    .to_owned(),
            };
            let resumed = command == "resume" && !i.error;
            if let Some(stamp) = i.feedback
                && !i.ready()
                && !i.available()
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
            "Close Vez and restore official Zed? You can choose which settings to keep.",
            "Vez を閉じて公式 Zed に戻しますか？ 続けて設定を引き継ぐか選べます。",
        ),
        "integrate" => i.t(
            "Close Vez and select the official Zed to replace?",
            "Vez を閉じて置き換える公式 Zed を選びますか？",
        ),
        "import-profile" => i.t(
            "Restart with a copy of your Zed settings and extensions? Your current profile is kept separately.",
            "公式 Zed の設定と拡張機能を取り込んで再起動しますか？ 現在の設定は別に残ります。",
        ),
        _ => i.t("Restart Vez to apply the update?", "Vez を再起動して更新しますか？"),
    };
    if !i.helper.is_file() {
        drop(window.prompt(
            PromptLevel::Warning,
            i.t("Run Setup to repair Vez.", "Setup から修復してください。"),
            None,
            &["OK"],
            cx,
        ));
        return;
    }
    let tool = i.helper.clone();
    let root = i.root.clone();
    let (detail, accept, cancel) = if op == "restart" {
        (
            Some(format!("{}\n{}", i.restart_detail(), i.t(
                "Vez will reopen your projects and tabs after the update.",
                "更新後に、開いていたプロジェクトとタブを復元します。",
            ))),
            i.t("Restart to Update", "再起動して更新"),
            i.t("Later", "後で"),
        )
    } else {
        (None, i.t("Continue", "続ける"), i.t("Cancel", "キャンセル"))
    };
    let response = window.prompt(
        PromptLevel::Info,
        message,
        detail.as_deref(),
        &[accept, cancel],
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
        let text = match i.progress {
            None => i.t("Checking…", "確認中…"),
            Some(86..=u8::MAX) => i.t("Installing…", "インストール中…"),
            Some(_) => i.t("Downloading…", "ダウンロード中…"),
        };
        let line = if cx.theme().appearance().is_light() {
            0x0069cc
        } else {
            0x878889
        };
        return h_flex()
            .id("vez-update-progress")
            .h(ButtonSize::Default.rems())
            .flex_none()
            .px_2()
            .tooltip(Tooltip::text(i.notice.clone()))
            .child(
                div()
                    .relative()
                    .child(Label::new(text).size(LabelSize::Small))
                    .when_some(i.progress, |el, n| {
                        el.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .w_full()
                                .h(px(1.))
                                .bg(cx.theme().colors().border)
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(f32::from(n) / 100.))
                                        .bg(gpui::rgb(line)),
                                ),
                        )
                    }),
            )
            .into_any_element();
    }
    if (i.available() || i.ready()) && !i.working && !(i.error && i.feedback.is_some()) {
        return i.restart_button("typst-restart", true, cx);
    }
    if i.feedback.is_some() {
        if i.error {
            return ui::UpdateButton::new(
                IconName::Warning,
                i.t("Update failed", "更新に失敗しました"),
            )
            .icon_color(Color::Warning)
            .tooltip(i.notice.clone())
            .with_dismiss()
            .on_click(|_, w, cx| check(w, cx))
            .on_dismiss(|_, _, cx| {
                cx.global_mut::<Installation>().feedback = None;
                cx.refresh_windows();
            })
            .into_any_element();
        }
        return h_flex()
            .px_2()
            .h(ButtonSize::Default.rems())
            .child(
                Label::new(i.t("Up to date", "最新版です"))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .into_any_element();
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
    let active = i.state["tabs"] == true;
    let update_button = Button::new("typst-update", t("Check for Updates", "更新を確認"))
        .style(ButtonStyle::Filled)
        .tooltip(Tooltip::text(t(
            "Check for a newer release without downloading it.",
            "新しいバージョンがあるか確認します。ダウンロードは開始しません。",
        )))
        .disabled(busy || !active)
        .on_click(|_, w, cx| check(w, cx));
    let enabled = i.state["auto"] == true && i.state["downloadOptIn"] == true;
    let prev = if i.state["usePrevious"] == true {
        "current"
    } else {
        "previous"
    };
    let previous = &i.state[prev];
    let can_switch = previous["tag"].is_string() && previous["tag"] != i.active()["tag"];
    let select_message = t(
        "Switch versions and pause automatic downloads?",
        "版を切り替え、自動ダウンロードを一時停止しますか？",
    );
    let mut panel = v_flex()
        .w_full()
        .gap_2()
        .child(Label::new(t("Updates", "アップデート")).weight(gpui::FontWeight::BOLD))
        .child(
            h_flex()
                .flex_wrap()
                .justify_between()
                .gap_2()
                .child(Label::new(i.version.clone()))
                .child(update_button)
                .when(ready || i.available(), |row| {
                    row.child(i.restart_button("typst-apply", false, cx))
                }),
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
            .label(t(
                "Download updates automatically",
                "更新を自動でダウンロード",
            ))
            .disabled(busy || !active)
            .tooltip(Tooltip::text(t("If this is off, Vez waits for you to click Update before downloading.", "オフにすると、「更新」を押すまでダウンロードを開始しません。")))
            .on_click(move |_, _, cx| run(if enabled { "pause" } else { "resume" }, cx)),
        )
        .child(
            Label::new(t("Vez checks for updates about every six hours while open, even when automatic downloads are off.",
                "自動ダウンロードがオフでも、Vez の起動中は約6時間ごとに更新を確認します。")).size(LabelSize::Small).color(Color::Muted),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .child(
                    Button::new("typst-versions", t("Choose version", "バージョンを選択"))
                        .tooltip(Tooltip::text(t(
                            "Browse available releases. Vez asks for confirmation before installing one.",
                            "インストールできるバージョンの一覧を表示します。変更前に確認画面が開きます。",
                        )))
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
    let help_ja = i.japanese || ui::vez_i18n::enabled();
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
        t("Restore official Zed", "公式 Zed に戻す")
    } else {
        t("Replace existing Zed", "既存の Zed に導入")
    };
    let installation = h_flex()
        .flex_wrap()
        .gap_2()
        .child(
            Button::new("typst-integration", target)
                .tooltip(Tooltip::text(if i.integrated {
                    t("Restore the original Zed and choose which settings to keep.", "公式 Zed を復元します。引き継ぐ設定は復元時に選べます。")
                } else {
                    t("Choose a Zed installation to replace. Vez keeps the original so you can restore it.", "置き換える Zed を選びます。復元できるよう元の実行ファイルを保存します。")
                }))
                .disabled(busy)
                .on_click(move |_, w, cx| after_exit(action, w, cx)),
        )
        .when(i.can_import, |p| {
            p.child(
                Button::new(
                    "import-profile",
                    t("Import Zed settings", "公式 Zed の設定を取り込む"),
                )
                .disabled(busy || ready)
                .on_click(|_, w, cx| after_exit("import-profile", w, cx)),
            )
        })
        .when(!i.integrated, |p| {
            let label = if active {
                t("Open official Zed by default", "起動先を公式 Zed に変更")
            } else {
                t("Use Vez", "起動先を戻す")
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
                t("Create desktop shortcut", "デスクトップにショートカットを作成"),
            )
            .disabled(busy)
            .on_click(|_, _, cx| run("shortcut", cx)),
        )
        .child(
            Button::new("typst-repair", t("Repair", "修復"))
                .tooltip(Tooltip::text(t("Reinstall the latest release and keep your settings and documents.", "原稿と設定を残したまま、最新版を再インストールします。")))
                .disabled(busy || ready)
                .on_click(move |_, w, cx| confirm("repair", repair_message, w, cx)),
        );
    let links = h_flex()
        .flex_wrap()
        .gap_2()
        .child(
            Button::new("typst-help", t("Help", "使い方"))
                .on_click(move |_, _, cx| cx.open_url(&manual_url("guide", help_ja))),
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
            Button::new(
                "typst-language",
                if i.japanese {
                    "Setup: English"
                } else {
                    "Setup: 日本語"
                },
            )
            .tooltip(Tooltip::text(t(
                "Change the language of Setup and update dialogs. The editor has its own language setting.",
                "セットアップと更新ダイアログの言語を切り替えます。エディタの表示言語は「日本語表示」で変更できます。",
            )))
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
        .child(
            Label::new(t("Installation and recovery", "インストールと復元"))
                .weight(gpui::FontWeight::BOLD),
        )
        .child(installation)
        .child(links)
        .into_any_element()
}
