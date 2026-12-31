// SPDX-License-Identifier: GPL-3.0-or-later
use super::writing_ui::{citation_choices_in_editor as pick, writing_label as t};
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use gpui::AsyncWindowContext as Cx;

use super::tool_catalog::modes;

async fn execute(
    feature: &'static str,
    action: &'static str,
    data: Value,
    cx: &mut Cx,
) -> Result<Value> {
    cx.background_spawn(async move {
        let mut script = include_str!("vez_research/portable.py").to_owned();
        if action == "run" {
            script.push('\n');
            if feature == "rdkit" {
                script += include_str!("vez_research/rdkit_worker.py");
            } else {
                script += include_str!("vez_research/common.py");
                script.push('\n');
                script += match feature {
                    "plots" | "regression" => include_str!("vez_research/charts.py"),
                    "diagrams" => include_str!("vez_research/diagrams.py"),
                    "algebra" => include_str!("vez_research/algebra.py"),
                    "crystals" => include_str!("vez_research/crystals.py"),
                    "spectra" => include_str!("vez_research/spectra.py"),
                    _ => anyhow::bail!("Unknown tool"),
                };
                script += "\nmain()\n";
            }
        }
        research::worker(
            script,
            include_str!("vez_research/portable.tsv"),
            feature,
            action,
            &data,
        )
        .await
    })
    .await
}

#[cfg(windows)]
async fn interpreter(ws: &WeakEntity<Workspace>, cx: &mut Cx) -> Result<bool> {
    use super::research_windows as runtime;
    use http_client::{HttpRequestExt, RedirectPolicy};
    if cx
        .background_spawn(async { runtime::installed() })
        .await?
        .is_some()
    {
        return Ok(true);
    }
    if pick(
        t("Python for research tools", "研究ツール用の Python"),
        vec![
            t("Cancel", "キャンセル").into(),
            t(
                "Install private CPython 3.14.11 from python.org · 12.1 MiB",
                "python.org から専用の CPython 3.14.11 を追加 · 12.1 MiB",
            )
            .into(),
        ],
        ws,
        cx,
    )
    .await?
        != Some(1)
    {
        return Ok(false);
    }
    let client = cx.update(|_, cx| cx.http_client())?;
    cx.background_spawn(async move {
        let req = http_client::Request::get(runtime::URL)
            .follow_redirects(RedirectPolicy::NoFollow)
            .timeout(Duration::from_secs(90))
            .body(http_client::AsyncBody::empty())?;
        let response = client.send(req).await?;
        ensure!(
            response.status().is_success(),
            "Python download failed ({})",
            response.status()
        );
        let bytes = compiler::read_limited(response.into_body(), runtime::SIZE).await?;
        runtime::install(&bytes)
    })
    .await?;
    Ok(true)
}

async fn prepare(
    feature: &'static str,
    enabled: bool,
    ws: &WeakEntity<Workspace>,
    cx: &mut Cx,
) -> Result<bool> {
    #[cfg(windows)]
    if !interpreter(ws, cx).await? {
        return Ok(false);
    }
    let state = execute(feature, "status", Value::Null, cx).await?;
    let ready = state["ready"] == true;
    let mut choices = vec![if ready {
        if enabled {
            t("Use tool", "使う").to_owned()
        } else {
            t("Enable and use", "有効にして使う").to_owned()
        }
    } else {
        let verb = if state["present"] == true {
            t("Update", "更新")
        } else {
            t("Install and enable", "追加して有効にする")
        };
        format!(
            "{verb}  ·  {:.1} MiB  ·  {}",
            state["size"].as_u64().unwrap_or(0) as f64 / 1048576.,
            state["packages"].as_str().unwrap_or("")
        )
    }];
    if state["present"] == true {
        choices.push(
            t(
                "Remove downloaded packages",
                "ダウンロードしたライブラリを削除",
            )
            .into(),
        );
    }
    if enabled {
        choices.push(t("Disable and keep packages", "ライブラリを残して無効にする").into());
    }
    let Some(i) = pick(t("Optional tools", "追加機能"), choices, ws, cx).await? else {
        return Ok(false);
    };
    if i == 0 && !ready {
        execute(feature, "install", Value::Null, cx).await?;
    }
    if i == 1 && state["present"] == true {
        if pick(
            t("Remove packages?", "ライブラリを削除しますか？"),
            vec![t("Cancel", "キャンセル").into(), t("Remove", "削除").into()],
            ws,
            cx,
        )
        .await?
            != Some(1)
        {
            return Ok(false);
        }
        execute(feature, "remove", Value::Null, cx).await?;
    }
    if (i == 0) != enabled {
        ws.update(cx, |_, cx| {
            if feature == "rdkit" {
                settings_ui::typst_features::set_rdkit(i == 0, cx)
            } else {
                settings_ui::typst_features::set_research(vec![(feature, i == 0)], cx)
            }
        })?;
    }
    Ok(i == 0)
}

#[path = "research_chemistry.rs"]
mod chemistry_ui;

fn locations(request: &Value) -> Result<(PathBuf, PathBuf, Vec<PathBuf>)> {
    Ok((
        PathBuf::from(request["root"].as_str().context("Missing project")?),
        PathBuf::from(request["file"].as_str().context("Missing source")?),
        serde_json::from_value(request["dirtyFiles"].clone())?,
    ))
}
async fn save_figure(
    request: &Value,
    svg: String,
    kind: &'static str,
    cx: &mut Cx,
) -> Result<String> {
    let (root, file, dirty) = locations(request)?;
    let folder = request["chemistryFolder"].as_str().unwrap_or("").to_owned();
    let top = request["chemistryAtRoot"] == true;
    cx.background_spawn(async move {
        research::save_figure(&root, &file, &folder, top, &svg, kind, &dirty)
    })
    .await
}

async fn options(
    feature: &str,
    mode: &str,
    mut data: Value,
    ws: &WeakEntity<Workspace>,
    cx: &mut Cx,
) -> Result<Option<Value>> {
    let mut fields = vec![];
    if matches!(feature, "plots" | "regression") {
        fields.extend([
            ("x", t("X column (default 1)", "X列（既定は1）")),
            ("y", t("Y columns (e.g. 2,3)", "Y列（例 2,3）")),
            (
                "sheet",
                t("Sheet or MATLAB variable", "シート名・MATLAB変数名"),
            ),
        ]);
    }
    if feature == "regression" {
        fields.push((
            "sigma",
            t(
                "Y standard deviation column (optional)",
                "Y の標準偏差列（任意）",
            ),
        ));
    }
    if matches!(feature, "plots" | "regression" | "spectra") {
        fields.extend([
            ("xlabel", t("X axis label", "横軸の名前")),
            ("ylabel", t("Y axis label", "縦軸の名前")),
        ]);
    }
    if feature == "algebra" {
        fields.push(("x", t("Variable (default x)", "変数（既定はx）")));
    }
    match mode {
        "integrate" => fields.push(("option", t("Bounds, e.g. 0,1", "積分区間（例 0,1）"))),
        "cell" => fields.push((
            "option",
            t("View (3D, ab, ac, bc)", "向き（3D、ab、ac、bc）"),
        )),
        "xrd" => fields.push(("option", t("Wavelength in Å", "波長（Å）"))),
        _ => (),
    }
    data["mode"] = json!(mode);
    for key in [
        "x", "y", "sigma", "xlabel", "ylabel", "sheet", "option", "data", "ext", "file",
    ] {
        if data[key].is_null() {
            data[key] = json!("");
        }
    }
    loop {
        let mut labels = vec![t("Run", "実行").to_owned()];
        labels.extend(
            fields
                .iter()
                .map(|(key, label)| format!("{label}   {}", data[*key].as_str().unwrap_or(""))),
        );
        let Some(i) = pick(t("Calculation settings", "計算の設定"), labels, ws, cx).await?
        else {
            return Ok(None);
        };
        if i == 0 {
            break;
        }
        let (key, label) = fields[i - 1];
        if let Some(value) = writing_picker::Input::Prompt(label)
            .ask(data[key].as_str().unwrap_or("").to_owned(), cx)
            .await?
        {
            data[key] = json!(value.trim());
        }
    }
    Ok(Some(data))
}

async fn result(
    mut output: Value,
    inputs: Option<Value>,
    request: &Value,
    ws: &WeakEntity<Workspace>,
    cx: &mut Cx,
) -> Result<Value> {
    let mut actions = vec![];
    let mut summary = output["text"].as_str().unwrap_or_default().to_owned();
    if let Some(values) = output["fields"].as_array() {
        let names = [
            t("Formula", "分子式"),
            t("Molecular weight", "分子量"),
            t("Exact mass", "精密質量"),
            "logP",
            "TPSA",
            "HBD",
            "HBA",
            "SMILES",
        ];
        let rows = names
            .iter()
            .zip(values)
            .map(|(k, v)| vec![k.to_string(), v.as_str().unwrap_or("").to_owned()])
            .collect::<Vec<_>>();
        summary = rows
            .iter()
            .map(|r| r.join("    "))
            .collect::<Vec<_>>()
            .join("\n");
        output["rows"] = json!(rows);
        output["svg"] = Value::String(String::from_utf8(
            B64.decode(output["svg"].as_str().context("Missing SVG")?)?,
        )?);
    }
    if output["svg"].is_string() {
        actions.push(("svg", t("Insert figure", "図を挿入")));
    }
    if output["math"].is_string() {
        actions.push(("math", t("Insert equation", "数式を挿入")));
    }
    if output["rows"].is_array() {
        actions.push(("rows", t("Insert editable table", "編集できる表を挿入")));
    }
    actions.push(("copy", t("Copy results", "結果をコピー")));
    let labels = actions
        .iter()
        .map(|a| a.1.to_owned())
        .chain(
            summary
                .lines()
                .take(24)
                .map(|s| s.chars().take(220).collect()),
        )
        .collect();
    let picture = if let Value::String(encoded) = output["png"].take() {
        Some(
            cx.background_spawn(async move {
                research::thumbnail(&encoded).map(writing_picker::Picture::new)
            })
            .await?,
        )
    } else {
        None
    };
    let Some(i) =
        writing_picker::preview(t("Results", "計算結果"), labels, picture, ws, cx).await?
    else {
        return Ok(Value::Null);
    };
    let action = actions.get(i).map(|a| a.0);
    if !matches!(action, Some("svg" | "math" | "rows")) {
        return Ok(json!({"clipboard":summary}));
    }
    // A cancelled prompt must not leave an unused SVG in the project.
    let mut reply = json!({"start":request["start"],"end":request["end"]});
    if let Some(inputs) = inputs {
        let mut labels = vec![
            t("Insert result only", "結果だけを挿入").to_owned(),
            t(
                "Include input as source comments",
                "入力を原稿のコメントに残す",
            )
            .to_owned(),
        ];
        let restoring = request["restoring"] == true;
        if restoring {
            labels.reverse();
        }
        let Some(choice) = pick(t("Insert into manuscript", "原稿に挿入"), labels, ws, cx).await?
        else {
            return Ok(Value::Null);
        };
        if choice == usize::from(!restoring) {
            research_inputs::validate(&inputs)?;
            reply["inputs"] = inputs;
        }
    }
    let code = match action {
        Some("svg") => {
            let Value::String(svg) = output["svg"].take() else {
                anyhow::bail!("Missing SVG")
            };
            save_figure(request, svg, "figure", cx).await?
        }
        Some("math") => output["math"]
            .as_str()
            .context("Missing equation")?
            .to_owned(),
        Some("rows") => {
            let rows = output["rows"]
                .as_array()
                .context("Missing results")?
                .iter()
                .map(|r| {
                    r.as_array()
                        .into_iter()
                        .flatten()
                        .map(|v| {
                            v.as_str()
                                .map(str::to_owned)
                                .unwrap_or_else(|| v.to_string())
                        })
                        .collect()
                })
                .collect();
            writing_table::Table::new(rows).source()?
        }
        _ => unreachable!(),
    };
    reply["text"] = Value::String(code);
    Ok(reply)
}

pub(super) async fn show(
    kind: &str,
    mut request: Value,
    ws: &WeakEntity<Workspace>,
    cx: &mut Cx,
) -> Result<Value> {
    let a = request["start"].as_u64().context("Missing start")? as usize;
    let b = request["end"].as_u64().context("Missing end")? as usize;
    let text = request["text"].take();
    let selected = text
        .as_str()
        .and_then(|s| s.get(a..b))
        .context("Invalid selection")?;
    request["restoring"] = json!(request["inputs"].is_object());
    if kind == "chemistry" {
        return chemistry_ui::show(request, text, a..b, ws, cx).await;
    }
    let (feature, data) = if request["inputs"].is_object() {
        let inputs = request["inputs"].take();
        let mode = inputs["mode"]
            .as_str()
            .context("Missing operation")?
            .to_owned();
        let feature =
            tool_catalog::feature_for_operation(&mode).context("Unknown research operation")?;
        if !prepare(feature, request["research"][feature] == true, ws, cx).await? {
            return Ok(Value::Null);
        }
        let Some(data) = options(feature, &mode, inputs, ws, cx).await? else {
            return Ok(Value::Null);
        };
        (feature, data)
    } else {
        let feature = tool_catalog::research_features()
            .find(|&id| request["feature"] == id)
            .context("Unknown research tool")?;
        if !prepare(feature, request["research"][feature] == true, ws, cx).await? {
            return Ok(Value::Null);
        }
        let modes = modes(feature);
        let Some(i) = pick(
            t("Operation", "処理を選択"),
            modes
                .iter()
                .map(|&(_, en, ja)| t(en, ja).to_owned())
                .collect(),
            ws,
            cx,
        )
        .await?
        else {
            return Ok(Value::Null);
        };
        let mode = modes[i].0;
        let mut sources = vec![];
        if !selected.is_empty() {
            sources.push((3, t("Use selection", "選択範囲を使う")));
        }
        let enter = if feature == "algebra" {
            t("Enter an expression", "式を入力")
        } else {
            t("Enter text", "テキストを入力")
        };
        sources.extend([
            (0, t("Open data file", "データファイルを開く")),
            (1, t("Paste from clipboard", "クリップボードから貼り付け")),
            (2, enter),
        ]);
        let Some(index) = pick(
            t("Input data", "入力データ"),
            sources.iter().map(|(_, s)| s.to_string()).collect(),
            ws,
            cx,
        )
        .await?
        else {
            return Ok(Value::Null);
        };
        let i = sources[index].0;
        let data = match i {
            0 => {
                let Some(file) = writing_ui::choose_file(cx).await? else {
                    return Ok(Value::Null);
                };
                cx.background_spawn(async move { research::read_data(&file) })
                    .await?
            }
            1 => {
                json!({"data":cx.update(|_,cx|cx.read_from_clipboard().and_then(|v|v.text()))?.context("Copy data first.")?})
            }
            2 => {
                let Some(values) = writing_form::prompt(
                    enter,
                    t("Continue", "次へ"),
                    vec![writing_form::Field::paragraph(t("Data", "データ"), "")],
                    ws,
                    cx,
                )
                .await?
                else {
                    return Ok(Value::Null);
                };
                json!({"data":values[0]})
            }
            _ => json!({"data":selected}),
        };
        ensure!(
            data["data"].as_str().unwrap_or("").len() <= 16 << 20,
            "Data exceeds 16 MiB"
        );
        let Some(data) = options(feature, mode, data, ws, cx).await? else {
            return Ok(Value::Null);
        };
        (feature, data)
    };
    let inputs = if request["keepInputs"] != true {
        None
    } else {
        (data["file"].as_str() == Some("")
            && data["data"].as_str().is_some_and(|s| s.len() <= 65536))
        .then(|| data.clone())
    };
    let out = execute(feature, "run", data, cx).await?;
    result(out, inputs, &request, ws, cx).await
}
