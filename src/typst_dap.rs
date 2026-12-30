// SPDX-License-Identifier: GPL-3.0-or-later
use super::{application_dir, path_of, source, workspace_root};
use anyhow::{Context as _, Result, ensure};
use dap::{
    DapRegistry, StartDebuggingRequestArguments,
    adapters::{
        DapDelegate, DebugAdapter, DebugAdapterBinary, DebugAdapterName, DebugTaskDefinition,
    },
};
use gpui::{App, AsyncApp, Context, Window, actions};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};
use task::{DebugScenario, ZedDebugConfig};
use workspace::Workspace;

struct Tinymist;
#[async_trait::async_trait(?Send)]
impl DebugAdapter for Tinymist {
    fn name(&self) -> DebugAdapterName {
        DebugAdapterName("Tinymist".into())
    }
    fn dap_schema(&self) -> Value {
        json!({"type":"object","required":["request","program"],"properties":{
            "program":{"type":"string"},"request":{"const":"launch"},"root":{"type":"string"},"stopOnEntry":{"type":"boolean"}}})
    }
    async fn config_from_zed_format(&self, scenario: ZedDebugConfig) -> Result<DebugScenario> {
        let dap::DebugRequest::Launch(launch) = scenario.request else {
            anyhow::bail!("Tinymist only supports launch")
        };
        Ok(DebugScenario {
            adapter: scenario.adapter,
            label: scenario.label,
            build: None,
            tcp_connection: None,
            config: json!({"request":"launch","program":launch.program,"root":launch.cwd,"stopOnEntry":scenario.stop_on_entry.unwrap_or(true)}),
        })
    }
    async fn get_binary(
        &self,
        delegate: &Arc<dyn DapDelegate>,
        scenario: &DebugTaskDefinition,
        _: Option<PathBuf>,
        _: Option<Vec<String>>,
        env: Option<collections::HashMap<String, String>>,
        _: &mut AsyncApp,
    ) -> Result<DebugAdapterBinary> {
        let mut configuration = scenario.config.clone();
        let file = PathBuf::from(
            configuration["program"]
                .as_str()
                .context("Missing Typst document")?,
        );
        ensure!(
            file.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("typ")),
            "Select a Typst file"
        );
        if !configuration["root"].is_string() {
            configuration["root"] = json!(delegate.worktree_root_path());
        }
        let runtime = application_dir()?
            .parent()
            .context("Missing Vez runtime")?
            .join("runtime");
        let binary = super::executable(&runtime, "tinymist");
        ensure!(binary.is_file(), "Tinymist is missing");
        Ok(DebugAdapterBinary {
            command: Some(binary.to_string_lossy().into_owned()),
            arguments: vec!["dap".into()],
            envs: env.unwrap_or_default(),
            cwd: binary.parent().map(|p| p.to_owned()),
            connection: None,
            request_args: StartDebuggingRequestArguments {
                request: self.request_kind(&configuration).await?,
                configuration,
            },
        })
    }
}
actions!(vez, [DebugTypst]);
pub(super) fn init(cx: &mut App) {
    cx.global::<DapRegistry>().add_adapter(Arc::new(Tinymist));
    cx.observe_new(|ws: &mut Workspace, window, _| {
        if window.is_none() {
            return;
        }
        ws.register_action(|ws, _: &DebugTypst, win, cx| {
            if let Err(err) = launch(ws, win, cx) {
                ws.show_error(err, cx);
            }
        });
    })
    .detach();
}
fn launch(ws: &mut Workspace, win: &mut Window, cx: &mut Context<Workspace>) -> Result<()> {
    let editor = ws
        .item_for_action(win, cx)
        .and_then(|i| i.act_as::<editor::Editor>(cx))
        .context("Open a Typst file")?;
    let file = source(&editor, cx).context("Save the Typst file first")?;
    let path = path_of(&file, cx).context("Missing path")?;
    let root = workspace_root(ws.project(), &path, cx)?;
    ensure!(
        !file.read(cx).is_dirty(),
        "Save your changes before debugging"
    );
    let worktree = ws
        .project()
        .read(cx)
        .find_worktree(&path, cx)
        .map(|(tree, _)| tree.read(cx).id());
    let scenario = DebugScenario {
        adapter: "Tinymist".into(),
        label: "Debug Typst".into(),
        build: None,
        tcp_connection: None,
        config: json!({"request":"launch","program":path,"root":root,"stopOnEntry":true}),
    };
    ws.start_debug_session(scenario, Default::default(), Some(file), worktree, win, cx);
    Ok(())
}
