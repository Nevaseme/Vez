// SPDX-License-Identifier: GPL-3.0-or-later
//! The chemical picker builds the same editable input on all hosts. Only an
//! explicit preview request renders a generated typed-smiles document.
use super::*;
use std::ops::Range;
use writing_form::Field;

pub(super) async fn show(
    mut request: Value,
    text: Value,
    selection: Range<usize>,
    ws: &WeakEntity<Workspace>,
    cx: &mut Cx,
) -> Result<Value> {
    let restoring = request["inputs"]["mode"] == "rdkit";
    let (raw, color) = if restoring {
        if !prepare("rdkit", request["rdkit"] == true, ws, cx).await? {
            return Ok(Value::Null);
        }
        let initial = request["inputs"]["data"]
            .as_str()
            .context("Missing SMILES")?;
        let Some(values) = writing_form::prompt(
            t("Analyze with RDKit", "RDKitで解析"),
            t("Calculate", "計算"),
            vec![Field::line("SMILES", initial)],
            ws,
            cx,
        )
        .await?
        else {
            return Ok(Value::Null);
        };
        (values[0].clone(), request["inputs"]["option"] == "color")
    } else {
        let (root, file, dirty) = locations(&request)?;
        let original = selection.clone();
        let (existing, selected) = cx
            .background_spawn(async move {
                let text = text.as_str().context("Missing selection")?;
                let saved = molecule_source::at(text, selection.clone(), &root, &file, &dirty)?;
                let selection = text.get(selection).context("Invalid selection")?.to_owned();
                anyhow::Ok((saved, selection))
            })
            .await?;
        let mut choices = [
            ("smiles", t("Structure", "構造式")),
            ("mol-formula", t("Molecular formula", "分子式")),
            ("mol-weight", t("Molecular weight", "分子量")),
            ("reaction", t("Reaction", "反応式")),
            ("molecule-grid", t("Molecule grid", "分子の一覧")),
            ("rdkit", t("Analyze with RDKit", "RDKitで解析")),
        ];
        if let Some(saved) = &existing {
            request["start"] = json!(saved.range.start);
            request["end"] = json!(saved.range.end);
            if saved.range != original {
                request["keepInputs"] = json!(false);
            }
            if let Some(index) = choices.iter().position(|t| t.0 == saved.function) {
                choices[..=index].rotate_right(1);
            }
        }
        let func = if request["feature"] == "rdkit" {
            "rdkit"
        } else {
            let Some(i) = pick(
                t("Chemistry", "化学"),
                choices.iter().map(|c| c.1.to_string()).collect(),
                ws,
                cx,
            )
            .await?
            else {
                return Ok(Value::Null);
            };
            choices[i].0
        };
        if func == "rdkit" && !prepare("rdkit", request["rdkit"] == true, ws, cx).await? {
            return Ok(Value::Null);
        }
        let initial = existing.as_ref().map(|old| old.input.as_str());
        let Some(input) = chemical(&selected, initial, func == "molecule-grid", ws, cx).await?
        else {
            return Ok(Value::Null);
        };
        let saved = existing.as_ref().filter(|s| s.function == func);
        let mut style = "";
        let mut color = false;
        if matches!(func, "smiles" | "rdkit") {
            let mut styles = vec![
                ("", false, t("Monochrome", "単色").to_owned()),
                ("", true, t("Color", "カラー").to_owned()),
            ];
            if func == "smiles" {
                for (id, name) in [
                    ("acs", "ACS"),
                    ("nature", "Nature"),
                    ("rsc", "RSC"),
                    ("wiley", "Wiley"),
                ] {
                    styles.push((id, false, name.to_owned()));
                    styles.push((id, true, format!("{name} · {}", t("Color", "カラー"))));
                }
            }
            if let Some(old) = saved
                && let Some(i) = styles
                    .iter()
                    .position(|v| v.0 == old.style && v.1 == old.color)
            {
                styles[..=i].rotate_right(1);
            }
            let Some(i) = pick(
                t("Style", "スタイル"),
                styles.iter().map(|s| s.2.clone()).collect(),
                ws,
                cx,
            )
            .await?
            else {
                return Ok(Value::Null);
            };
            style = styles[i].0;
            color = styles[i].1;
        } else if func == "reaction" {
            let mut arrows = [("", "→"), ("equilibrium", "⇌")];
            if saved.is_some_and(|s| s.style == "equilibrium") {
                arrows.reverse();
            }
            let Some(i) = pick(
                t("Reaction arrow", "反応矢印"),
                arrows.iter().map(|a| a.1.to_string()).collect(),
                ws,
                cx,
            )
            .await?
            else {
                return Ok(Value::Null);
            };
            style = arrows[i].0;
        }
        if func != "rdkit" {
            let code = research::molecule(func, &input, style, color)?;
            return insert(
                &request,
                func,
                code,
                existing.is_some_and(|e| e.svg),
                ws,
                cx,
            )
            .await;
        }
        (input, color)
    };
    let data = json!({"smiles":research::smiles(&raw)?,"colors":color});
    let inputs = (request["keepInputs"] == true).then(
        || json!({"data":data["smiles"],"mode":"rdkit","option":if color {"color"} else {"mono"}}),
    );
    let out = execute("rdkit", "run", data, cx).await?;
    result(out, inputs, &request, ws, cx).await
}

async fn insert(
    request: &Value,
    func: &str,
    code: String,
    svg_first: bool,
    ws: &WeakEntity<Workspace>,
    cx: &mut Cx,
) -> Result<Value> {
    let direct = t("Insert editable Typst", "編集できる Typst を挿入");
    let preview = t(
        "Preview / SVG · may download typed-smiles",
        "プレビュー・SVG（必要時に typed-smiles を取得）",
    );
    let mut labels = vec![direct.to_owned(), preview.to_owned()];
    if svg_first {
        labels.reverse()
    }
    let Some(i) = pick(t("Structure output", "構造式の出力"), labels, ws, cx).await? else {
        return Ok(Value::Null);
    };
    let mut reply =
        json!({"text":code,"start":request["start"],"end":request["end"],"chemistry":func});
    if i == usize::from(svg_first) {
        return Ok(reply);
    }
    let (svg, picture) = cx
        .background_spawn(async move {
            let svg = molecule_source::render(&code).await?;
            let frame = live_pages::render_page(&B64.encode(svg.as_bytes()), 640, None, false)?;
            let rgba = image::RgbaImage::from_raw(frame.width, frame.height, frame.pixels())
                .context("Invalid preview")?;
            anyhow::Ok((
                molecule_source::tagged(&svg, &code)?,
                writing_picker::Picture::bgra(rgba),
            ))
        })
        .await?;
    let Some(i) = writing_picker::preview(
        t("Structure preview", "構造式のプレビュー"),
        vec![
            t("Insert editable SVG", "再編集できる SVG を挿入").to_owned(),
            direct.to_owned(),
        ],
        Some(picture),
        ws,
        cx,
    )
    .await?
    else {
        return Ok(Value::Null);
    };
    if i == 0 {
        reply["text"] = json!(save_figure(request, svg, "structure", cx).await?);
        reply["chemistry"] = Value::Null;
    }
    Ok(reply)
}

async fn chemical(
    selected: &str,
    initial: Option<&str>,
    grid: bool,
    ws: &WeakEntity<Workspace>,
    cx: &mut Cx,
) -> Result<Option<String>> {
    let selected = if initial.is_some() { "" } else { selected };
    let mut choices = vec![
        t("Enter a name or SMILES", "名前・SMILESを入力"),
        t("Look up a name on PubChem", "PubChemで物質名を検索"),
        t("Paste from clipboard", "クリップボードから貼り付け"),
    ];
    if !selected.is_empty() {
        choices.insert(0, t("Use selection", "選択範囲を使う"));
    }
    let Some(i) = pick(
        t("Molecule or reaction", "分子または反応式"),
        choices.into_iter().map(String::from).collect(),
        ws,
        cx,
    )
    .await?
    else {
        return Ok(None);
    };
    let raw = match i.checked_sub(usize::from(!selected.is_empty())) {
        None => selected.to_string(),
        Some(0) => {
            let initial = initial.unwrap_or_default();
            let field = if grid {
                Field::paragraph(t("One molecule per line", "1 行に 1 分子"), initial)
            } else {
                Field::line(
                    t(
                        "Name, SMILES or reaction (CCO>>CC=O)",
                        "名前、SMILES、反応式（CCO>>CC=O）",
                    ),
                    initial,
                )
            };
            let Some(mut values) = writing_form::prompt(
                t("Molecule or reaction", "分子または反応式"),
                t("Continue", "次へ"),
                vec![field],
                ws,
                cx,
            )
            .await?
            else {
                return Ok(None);
            };
            values.remove(0)
        }
        Some(1) => {
            let Some(values) = writing_form::prompt(
                t("Look up a name on PubChem", "PubChem で物質名を検索"),
                t("Continue", "次へ"),
                vec![Field::line(t("Name to look up", "検索する物質名"), "")],
                ws,
                cx,
            )
            .await?
            else {
                return Ok(None);
            };
            let name = research::query(&values[0])?;
            if pick(
                t(
                    "Send this name to PubChem?",
                    "この名前をPubChemに送信しますか？",
                ),
                vec![name.clone()],
                ws,
                cx,
            )
            .await?
            .is_none()
            {
                return Ok(None);
            }
            let url = format!(
                "https://pubchem.ncbi.nlm.nih.gov/rest/pug/compound/name/{}/property/Title,MolecularFormula,SMILES,IUPACName/JSON?name_type=complete",
                urlencoding::encode(&name)
            );
            let data: Value =
                serde_json::from_str(&writing_ui::citation_response(url, false, cx).await?)?;
            let hits = data["PropertyTable"]["Properties"]
                .as_array()
                .context("No match")?
                .iter()
                .filter_map(|item| {
                    let s = research::smiles(item["SMILES"].as_str()?).ok()?;
                    Some((
                        format!(
                            "{}   {}   CID {}   {}",
                            item["Title"]
                                .as_str()
                                .or_else(|| item["IUPACName"].as_str())?,
                            item["MolecularFormula"].as_str()?,
                            item["CID"].as_u64()?,
                            s
                        ),
                        s,
                    ))
                })
                .take(50)
                .collect::<Vec<_>>();
            ensure!(
                !hits.is_empty(),
                "{}",
                t(
                    "No match. Try an English name.",
                    "英語名でもお試しください。"
                )
            );
            return Ok(pick(
                t("Confirm compound", "物質を確認"),
                hits.iter().map(|v| v.0.clone()).collect(),
                ws,
                cx,
            )
            .await?
            .map(|i| hits[i].1.to_owned()));
        }
        _ => cx
            .update(|_, cx| cx.read_from_clipboard().and_then(|it| it.text()))?
            .context("Copy text first.")?,
    };
    ensure!(raw.len() <= 4096, "Input too long");
    let isomers: &[&str] = match raw.trim().to_ascii_lowercase().as_str() {
        "キシレン" | "xylene" => &["o-xylene", "m-xylene", "p-xylene"],
        "プロパノール" | "propanol" => &["1-propanol", "2-propanol"],
        _ => return Ok(Some(raw.trim().to_owned())),
    };
    Ok(pick(
        t("Choose an isomer", "異性体を選択"),
        isomers.iter().map(|s| s.to_string()).collect(),
        ws,
        cx,
    )
    .await?
    .map(|i| isomers[i].to_string()))
}
