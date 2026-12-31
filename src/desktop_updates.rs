// SPDX-License-Identifier: GPL-3.0-or-later
//! Manual update checks for read-only desktop installations.
use super::desktop_release as release;
use super::*;
use gpui::{Global, PromptLevel, SharedString};
use std::sync::atomic::AtomicBool;
use ui::vez_i18n::text as t;

actions!(
    vez,
    [
        /// Check for a verified Vez update.
        #[action(deprecated_aliases = ["zed_typst::CheckForUpdates"])]
        CheckForUpdates,
    ]
);

struct NativeVersion(String);
impl Global for NativeVersion {}

static BUSY: AtomicBool = AtomicBool::new(false);
struct Request;
impl Drop for Request {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

pub(super) fn init(cx: &mut App) {
    #[cfg(unix)]
    let version = std::env::current_exe()
        .ok()
        .and_then(|path| {
            desktop_bundle::Bundle::discover(path.parent()?)
                .ok()
                .flatten()
        })
        .map(|b| b.version);
    #[cfg(not(unix))]
    let version: Option<String> = None;
    let Some(version) = version else { return };
    cx.set_global(NativeVersion(version));
    cx.set_global(auto_update::ManagedUpdates {
        check,
        about: |cx| {
            Some(SharedString::from(format!(
                "Vez {}",
                cx.global::<NativeVersion>().0
            )))
        },
        title: |_| gpui::Empty.into_any_element(),
    });
    cx.observe_new(move |ws: &mut Workspace, _, _| {
        ws.register_action(|_, _: &CheckForUpdates, window, cx| check(window, cx));
    })
    .detach();
}

fn check(window: &mut Window, cx: &mut App) {
    if BUSY.swap(true, Ordering::AcqRel) {
        drop(window.prompt(
            PromptLevel::Info,
            t(
                "A Vez update check is already running.",
                "更新の確認またはダウンロードが進行中です。",
            ),
            None,
            &["OK"],
            cx,
        ));
        return;
    }
    let guard = Request;
    window
        .spawn(cx, async move |cx| {
            let _guard = guard;
            let result = download(cx).await;
            let _ = cx.update(|win, cx| match result {
                Ok(Some(path)) => cx.reveal_path(&path),
                Ok(None) => {}
                Err(err) => show_error(win, cx, err),
            });
        })
        .detach()
}

fn show_error(win: &mut Window, cx: &mut App, err: anyhow::Error) {
    log::warn!("Vez update: {err}");
    let title = t(
        "Could not verify a Vez update for this system.",
        "この環境の更新を確認できませんでした。",
    );
    let detail = t(
        "Check the network, package availability and your Downloads folder. Existing files were kept.",
        "接続状況、配布ファイルの有無、ダウンロード先を確認してください。既存ファイルは保持しました。",
    );
    drop(win.prompt(PromptLevel::Warning, title, Some(detail), &["OK"], cx));
}

async fn download(cx: &mut gpui::AsyncWindowContext) -> Result<Option<PathBuf>> {
    let (client, current) =
        cx.update(|_, cx| (cx.http_client(), cx.global::<NativeVersion>().0.clone()))?;
    let http = client.clone();
    let latest = cx
        .background_spawn(async move {
            smol::future::or(
                async {
                    let mut response = http.get(release::FEED, Default::default(), false).await?;
                    ensure!(
                        response.status().is_success(),
                        "Vez update feed unavailable"
                    );
                    let bytes = compiler::read_limited(response.body_mut(), 2 << 20).await?;
                    release::select(
                        &serde_json::from_slice(&bytes)?,
                        &current,
                        std::env::consts::OS,
                        std::env::consts::ARCH,
                    )
                },
                async {
                    smol::Timer::after(Duration::from_secs(15)).await;
                    anyhow::bail!("Request timed out")
                },
            )
            .await
        })
        .await?;
    let Some(asset) = latest else {
        cx.update(|win, cx| {
            drop(win.prompt(
                PromptLevel::Info,
                t("Vez is up to date.", "Vez は最新版です。"),
                None,
                &["OK"],
                cx,
            ))
        })?;
        return Ok(None);
    };
    let prompt = format!("Vez {}", asset.version);
    let detail = t(
        "Download this update and verify its SHA-256? Open the package yourself to install it.",
        "更新をダウンロードして SHA-256 を照合しますか？ 保存後にパッケージを開いてください。",
    );
    let choices = [t("Download", "ダウンロード"), t("Cancel", "キャンセル")];
    let answer = cx
        .update(|win, cx| win.prompt(PromptLevel::Info, &prompt, Some(detail), &choices, cx))?
        .await?;
    if answer != 0 {
        return Ok(None);
    }
    let file = cx
        .background_spawn(async move {
            smol::future::or(
                async {
                    let dir = dirs::download_dir().context("Missing downloads directory")?;
                    let mut response = client.get(&asset.url, Default::default(), true).await?;
                    ensure!(response.status().is_success(), "Vez download failed");
                    asset.save(&dir, response.body_mut()).await
                },
                async {
                    smol::Timer::after(Duration::from_secs(600)).await;
                    anyhow::bail!("Download timed out")
                },
            )
            .await
        })
        .await?;
    Ok(Some(file))
}
