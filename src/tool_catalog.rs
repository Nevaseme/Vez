// SPDX-License-Identifier: GPL-3.0-or-later
//! The writing menu and its research-only view share the same commands.
//! Loading the catalog must not probe Python, packages or project files.

#[derive(Clone, Copy, PartialEq)]
pub enum Group {
    References,
    Insert,
    Research,
    Review,
    Notes,
    Document,
    Output,
}

use Group::*;

impl Group {
    pub fn labels(self) -> (&'static str, &'static str) {
        match self {
            References => ("References", "文献"),
            Insert => ("Insert", "挿入"),
            Research => ("Research", "研究"),
            Review => ("Review", "校正"),
            Notes => ("Notes", "ノート"),
            Document => ("Document", "原稿"),
            Output => ("Output", "出力"),
        }
    }
}

#[derive(Clone, Copy)]
enum Scope {
    Always,
    Source,
    Typst,
    Markdown,
    External,
}
use Scope::*;

pub struct Tool {
    pub id: &'static str,
    pub group: Group,
    pub en: &'static str,
    pub ja: &'static str,
    scope: Scope,
    terms: &'static str,
}

impl Tool {
    pub fn search_key(&self) -> String {
        let (group, category) = self.group.labels();
        format!(
            "{} {} {} {group} {category} {} {}",
            self.id,
            self.en,
            self.ja,
            self.terms,
            if self.group == Research {
                "research tools 研究ツール"
            } else {
                ""
            }
        )
        .to_lowercase()
    }
}

macro_rules! catalog {
    ($(($id:literal, $group:ident, $scope:ident, $en:literal, $ja:literal, $terms:literal)),+ $(,)?) => {
        pub const TOOLS: &[Tool] = &[$(Tool { id: $id, group: $group, scope: $scope, en: $en, ja: $ja, terms: $terms }),+];
    }
}

#[rustfmt::skip]
catalog![
    ("cite", References, Source, "Citations and bibliography", "引用と参考文献", "BibTeX DOI arXiv Zotero 文献管理"),
    ("reference", References, Source, "Open cited PDF", "引用した文献の PDF を開く", "attachment 添付"),

    ("grid", Insert, Typst, "Insert or edit table", "表を挿入・編集", "CSV TSV spreadsheet セル"),
    ("paste", Insert, Typst, "Paste image as figure", "画像を図として貼り付け", "caption clipboard キャプション"),
    ("math", Insert, Typst, "Convert LaTeX math selection", "選択した LaTeX 数式を変換", "equation"),

    ("research", Research, Typst, "Research tools…", "研究ツール…", ""),
    ("plots", Research, Typst, "Scientific plots", "学術グラフ", "chart CSV Excel MAT 散布図 折れ線 棒グラフ"),
    ("regression", Research, Typst, "Regression and curve fitting", "回帰分析・曲線近似", "fit CSV Excel MAT sigma 重み付き 最小二乗 ガウス"),
    ("algebra", Research, Typst, "Symbolic math (SymPy)", "数式計算 (SymPy)", "calculus 微分 積分 方程式 因数分解"),
    ("diagrams", Research, Typst, "Diagrams (Mermaid / DOT)", "模式図 (Mermaid / DOT)", "Graphviz flowchart フローチャート"),
    ("crystals", Research, Typst, "Crystal structures and XRD", "結晶構造・粉末 XRD", "CIF diffraction 単位格子 X線回折"),
    ("spectra", Research, Typst, "Spectra (IR / Raman / NMR)", "スペクトル (IR / Raman / NMR)", "JCAMP-DX 赤外 ラマン"),
    ("chemistry", Research, Typst, "Structures and reactions (SMILES)", "化学構造式・反応図 (SMILES)", "molecule formula weight PubChem 物質名 分子式 分子量"),
    ("rdkit", Research, Typst, "Molecular properties (RDKit)", "分子物性の計算 (RDKit)", "chemistry SMILES 化学 物性値"),

    ("spell", Review, Source, "Check spelling", "スペルチェック", "辞書 Hunspell"),
    ("fix", Review, Typst, "Fix at cursor", "カーソル位置の修正候補", "corrections 括弧"),
    ("review", Review, Source, "Review comments and suggestions", "コメントと修正案を確認", "レビュー"),

    ("notes", Notes, Markdown, "Markdown notes", "Markdown ノート", "見出し"),
    ("links", Notes, Markdown, "Links and backlinks", "リンクと参照元", "Markdown バックリンク"),

    ("recovery", Document, Source, "Save or recover draft", "下書きの保存・復元", "restore autosave 履歴 差分 自動保存"),
    ("new", Document, Always, "New from template", "テンプレートから作成", "new document 新規作成 ひな型"),

    ("export", Output, Source, "Export pages or source archive", "ページや原稿一式を書き出す", "PNG SVG ZIP"),
    ("present", Output, Typst, "Present saved document", "保存した原稿で発表する", "slides presentation スライド"),
    ("external", Output, External, "Preview saved LaTeX or Quarto", "保存した LaTeX・Quarto 原稿をプレビュー", "tex qmd"),
];

pub fn visible(ext: &str, research_only: bool) -> impl Iterator<Item = &'static Tool> {
    let typst = ext == "typ";
    let markdown = matches!(ext, "md" | "markdown" | "mdx" | "mdwn" | "mdc");
    let external = matches!(ext, "tex" | "qmd");
    TOOLS.iter().filter(move |t| {
        (!research_only || (t.group == Research && t.id != "research"))
            && match t.scope {
                Always => true,
                Source => typst || markdown || external,
                Typst => typst,
                Markdown => markdown,
                External => external,
            }
    })
}

// Show one research entry when browsing the writing menu, but search
// across all of its children without requiring a second picker.
pub fn matches(tool: &Tool, key: &str, query: &str, research_only: bool) -> bool {
    if query.is_empty() {
        return research_only || tool.group != Research || tool.id == "research";
    }
    tool.id != "research" && query.split_whitespace().all(|term| key.contains(term))
}

pub fn research_features() -> impl Iterator<Item = &'static str> {
    visible("typ", true)
        .map(|t| t.id)
        .filter(|id| !matches!(*id, "chemistry" | "rdkit"))
}

pub fn feature_for_operation(mode: &str) -> Option<&'static str> {
    visible("typ", true)
        .find(|t| modes(t.id).iter().any(|op| op.0 == mode))
        .map(|t| t.id)
}

pub fn modes(feature: &str) -> &'static [(&'static str, &'static str, &'static str)] {
    match feature {
        "plots" => &[
            ("line", "Line", "折れ線"),
            ("scatter", "Scatter", "散布図"),
            ("points", "Connected points", "点と線"),
            ("bars", "Bars", "棒グラフ"),
        ],
        "regression" => &[
            ("linear", "Linear", "直線"),
            ("quadratic", "Quadratic", "二次式"),
            ("cubic", "Cubic", "三次式"),
            ("exponential", "Exponential", "指数関数"),
            ("gaussian", "Gaussian", "ガウス関数"),
        ],
        "algebra" => &[
            ("differentiate", "Differentiate", "微分"),
            ("integrate", "Integrate", "積分"),
            ("solve", "Solve", "方程式を解く"),
            ("simplify", "Simplify", "式を簡単にする"),
            ("expand", "Expand", "展開"),
            ("factor", "Factor", "因数分解"),
        ],
        "diagrams" => &[
            ("mermaid", "Mermaid", "Mermaid"),
            ("dot", "Graphviz DOT", "Graphviz DOT"),
        ],
        "crystals" => &[
            ("cell", "Unit cell", "単位格子"),
            ("xrd", "Powder XRD", "粉末X線回折"),
        ],
        "spectra" => &[
            ("ir", "IR", "赤外"),
            ("raman", "Raman", "ラマン"),
            ("nmr", "NMR", "NMR"),
        ],
        "rdkit" => &[("rdkit", "RDKit", "RDKit")],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_respects_document_and_language() {
        let find = |ext, q: &str| {
            visible(ext, false)
                .filter(|t| matches(t, &t.search_key(), &q.to_lowercase(), false))
                .map(|t| t.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(find("typ", "").len(), 13);
        assert!(find("typ", "").contains(&"research"));
        assert!(!find("typ", "").contains(&"plots"));
        assert_eq!(find("typ", "研究").len(), 8);
        assert_eq!(find("typ", "研究 XRD"), ["crystals"]);
        assert_eq!(find("typ", "回帰 sigma"), ["regression"]);
        assert_eq!(find("typ", "RDKit"), ["rdkit"]);
        assert_eq!(find("typ", "PubChem"), ["chemistry"]);
        assert_eq!(find("typ", "DOI"), ["cite"]);
        assert!(find("md", "XRD").is_empty());
        assert_eq!(find("md", "backlinks"), ["links"]);
        assert_eq!(find("qmd", "Quarto"), ["external"]);
        assert_eq!(find("", ""), ["new"]);
        assert!(!find("typ", "").contains(&"external"));
    }
    #[test]
    fn one_route_for_each_calculation() {
        let mut ids = std::collections::HashSet::new();
        let mut operations = std::collections::HashSet::new();
        for t in TOOLS {
            assert!(ids.insert(t.id));
            for &(op, _, _) in modes(t.id) {
                assert!(operations.insert(op));
                assert_eq!(feature_for_operation(op), Some(t.id));
            }
        }
        assert_eq!(visible("typ", true).count(), 8);
        assert_eq!(research_features().count(), 6);
        assert_eq!(feature_for_operation("custom"), None);
        assert_eq!(feature_for_operation("rdkit"), Some("rdkit"));
    }
}
