// SPDX-License-Identifier: GPL-3.0-or-later
//! Resolve a rectangular, static Typst table. No function evaluation,
//! layout inference for merged cells, or execution of spreadsheet formulas.
use super::super::paper_scan::callee;
use super::{delimited, field, paper_number, read_cells};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use typst_syntax::{LinkedNode, Side, SyntaxKind as K, ast, ast::AstNode as _};

fn positional(call: ast::FuncCall<'_>) -> Option<Vec<ast::Expr<'_>>> {
    let mut args = Vec::new();
    for arg in call.args().items() {
        match arg {
            ast::Arg::Pos(expr) => args.push(expr),
            ast::Arg::Spread(_) => return None,
            ast::Arg::Named(_) => {}
        }
    }
    Some(args)
}

fn cell(expr: ast::Expr<'_>) -> Option<String> {
    let ast::Expr::ContentBlock(block) = expr else {
        return None;
    };
    let mut value = String::new();
    for node in block.body().to_untyped().children() {
        match node.kind() {
            K::Text | K::Space => value.push_str(node.leaf_text()),
            K::Hash => {}
            K::FuncCall => {
                let call = node.cast::<ast::FuncCall>()?;
                if callee(call) != "text" {
                    return None;
                }
                let args = positional(call)?;
                let [ast::Expr::Str(s)] = args.as_slice() else {
                    return None;
                };
                value.push_str(&s.get());
            }
            _ => return None,
        }
    }
    Some(value.trim().to_owned())
}

fn extract(text: &str, offset: usize, width: usize) -> Option<Vec<String>> {
    let tree = typst_syntax::parse(text);
    let root = LinkedNode::new(&tree);
    let label = root.leaf_at(offset, Side::After)?;
    if label.kind() != K::Label {
        return None;
    }
    let previous = label.prev_sibling()?;
    let mut table = previous.cast::<ast::FuncCall>()?;
    if callee(table) == "figure" {
        let args = positional(table)?;
        let [ast::Expr::FuncCall(inner)] = args.as_slice() else {
            return None;
        };
        table = *inner;
    }
    if callee(table) != "table" {
        return None;
    }
    let mut columns = None;
    for arg in table.args().items() {
        if let ast::Arg::Named(n) = arg
            && n.name().as_str() == "columns"
        {
            if columns.is_some() {
                return None;
            }
            columns = Some(match n.expr() {
                ast::Expr::Int(n) => usize::try_from(n.get()).ok()?,
                ast::Expr::Array(a) => a
                    .items()
                    .map(|v| matches!(v, ast::ArrayItem::Pos(_)).then_some(()))
                    .collect::<Option<Vec<_>>>()?
                    .len(),
                _ => return None,
            });
        }
    }
    if columns.unwrap_or(1) != width {
        return None;
    }
    let mut cells = Vec::new();
    for arg in positional(table)? {
        if let ast::Expr::FuncCall(call) = arg {
            let ast::Expr::FieldAccess(f) = call.callee() else {
                return None;
            };
            if !cells.is_empty()
                || f.field().as_str() != "header"
                || !matches!(f.target(),ast::Expr::Ident(id) if id.as_str()=="table")
            {
                return None;
            }
            for heading in positional(call)? {
                cells.push(cell(heading)?);
            }
            if cells.len() % width != 0 {
                return None;
            }
        } else {
            cells.push(cell(arg)?);
        }
        if cells.len() > 50000 {
            return None;
        }
    }
    Some(cells)
}

pub(super) fn evaluate(
    check: &Value,
    sources: &BTreeMap<String, String>,
    files: &BTreeMap<String, Value>,
    labels: &[Value],
    budget: &mut usize,
) -> Result<Value> {
    let anchor = field(check, "table")?;
    let csv = field(check, "csv")?;
    let headers = check
        .get("headerRows")
        .map(|v| {
            v.as_u64()
                .filter(|v| *v <= 5000)
                .context("Invalid table headerRows")
        })
        .transpose()?
        .unwrap_or(0) as usize;
    ensure!(
        anchor.len() <= 1024 && check.get("pdf").is_none(),
        "Expected a table and a CSV"
    );
    let mut result = json!({"id":check["id"],"kind":"table","anchor":anchor,"headerRows":headers,
        "state":"unverifiable","reason":"anchor_missing","mismatchCount":null,
        "expected":null,"observed":null,"evidence":{"path":csv}});
    let mut candidates = labels.iter().filter(|label| label["value"] == anchor);
    let Some(label) = candidates.next() else {
        return Ok(result);
    };
    if candidates.next().is_some() || label["conditional"] == true {
        result["reason"] = json!("anchor_ambiguous");
        return Ok(result);
    }
    for name in ["path", "line", "column"] {
        result[name] = label[name].clone();
    }
    let Some(text) = label["path"].as_str().and_then(|name| sources.get(name)) else {
        return Ok(result);
    };
    result["reason"] = json!("csv_missing");
    if !files.get(csv).is_some_and(|file| file["kind"] == "csv") {
        return Ok(result);
    }
    result["reason"] = json!("csv_invalid");
    let Some(data) = sources.get(csv) else {
        return Ok(result);
    };
    *budget = budget
        .checked_sub(text.len() + data.len())
        .context("Table searches exceed inspection limit")?;
    let mut source = Vec::new();
    let Some((height, width)) = delimited(data, ',', |_, _, s| source.push(s)) else {
        return Ok(result);
    };
    result["reason"] = json!("table_unverifiable");
    let Some(cells) = extract(
        text,
        label["start"].as_u64().context("Invalid table position")? as usize,
        width,
    ) else {
        return Ok(result);
    };
    if cells.len() != height * width || headers >= height {
        return Ok(result);
    }
    let (mut count, mut mismatches) = (0, 0);
    for (i, (actual, expected)) in cells.iter().zip(&source).enumerate().skip(headers * width) {
        let expected = expected.trim();
        let x = paper_number::quantity(actual);
        let y = paper_number::quantity(expected);
        if x.is_none() && y.is_none() {
            continue;
        }
        count += 1;
        if x != y {
            mismatches += 1;
            if mismatches == 1 {
                let (row, col) = ((i / width + 1) as u64, (i % width + 1) as u64);
                let request = json!({"csv":csv,"row":row,"column":col});
                let proof = &mut result["evidence"];
                proof["row"] = json!(row);
                proof["csvColumn"] = json!(col);
                if let Some(c) = read_cells(data, csv, &[request])
                    .and_then(|mut cells| cells.remove(&(row, col)))
                {
                    proof["line"] = json!(c.line);
                    proof["column"] = json!(c.column);
                }
                result["observed"] = json!(actual.chars().take(1024).collect::<String>());
                result["expected"] = json!(expected.chars().take(1024).collect::<String>());
            }
        }
    }
    if count > 0 {
        result["mismatchCount"] = json!(mismatches);
        result["checkedCells"] = json!(count);
        result["state"] = json!(if mismatches > 0 {
            "candidate"
        } else {
            "consistent"
        });
        result["reason"] = json!(if mismatches > 0 {
            "table_value_mismatch"
        } else {
            "table_values_match"
        });
    }
    Ok(result)
}
