# Only operate on a private checkout created by builder/Build-Editor.ps1.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Source)
$ErrorActionPreference = 'Stop'
$Source = (Resolve-Path -LiteralPath $Source).Path
$basePath = $PSScriptRoot
$build = (Resolve-Path -LiteralPath (Join-Path $basePath '.build')).Path
$comparison = if ($env:OS -eq 'Windows_NT') { [StringComparison]::OrdinalIgnoreCase } else { [StringComparison]::Ordinal }
if (-not $Source.StartsWith($build + [IO.Path]::DirectorySeparatorChar, $comparison)) {
    throw "Expected a checkout under $build"
}
function Read-Original([string]$Name) {
    $lines = git -C $Source show "HEAD:$Name"
    if ($LASTEXITCODE -ne 0) { throw "Missing upstream file $Name" }
    return ($lines -join [char]10) + [char]10
}
function Add-At([string]$Body, [string]$Anchor, [string]$Addition, [switch]$Before) {
    $where = $Body.IndexOf($Anchor, [StringComparison]::Ordinal)
    if ($where -lt 0 -or $where -ne $Body.LastIndexOf($Anchor, [StringComparison]::Ordinal)) {
        throw "Upstream changed: expected exactly one occurrence of $Anchor"
    }
    if (!$Before) { $where += $Anchor.Length }
    return $Body.Insert($where, $Addition)
}
function Write-IfDifferent([string]$Name, [string]$Body) {
    $path = Join-Path $Source $Name
    if ((Test-Path -LiteralPath $path) -and [IO.File]::ReadAllText($path).Replace([string][char]13,'') -ceq $Body) { return }
    [IO.File]::WriteAllText($path,$Body,[Text.UTF8Encoding]::new($false))
}
$lf = [string][char]10
# Build the isolated reader from the same lockfile and license inventory.
$cliManifest = Read-Original 'crates/cli/Cargo.toml'
$cliManifest = Add-At $cliManifest '[dependencies]' ($lf+'libloading = "=0.8.9"'+$lf+'serde_json.workspace = true')
$cliManifest += $lf+'[[bin]]'+$lf+'name = "vez-pdf"'+$lf+'path = "src/pdf_worker.rs"'+$lf
Write-IfDifferent 'crates/cli/Cargo.toml' $cliManifest
# Use the single-instance CLI channel even on a cold start. Windows normally
# sends no environment. Consume this marker before opening the workspace.
$client = Read-Original 'crates/cli/src/main.rs'
$client = Add-At $client '    zed: Option<PathBuf>,' ($lf+'    #[arg(long, hide = true)]'+$lf+'    vez_preview: bool,')
$envAnchor = '            // So we don''t need to pass env vars explicitly.'+$lf+'            None'
if (!$client.Contains($envAnchor)) { throw 'Upstream changed: CLI Windows environment' }
$client = $client.Replace($envAnchor,@'
            if args.vez_preview {
                Some(
                    [("VEZ_OPEN_PREVIEW".to_owned(), "1".to_owned())]
                        .into_iter()
                        .collect(),
                )
            } else {
                None
            }
'@)
Write-IfDifferent 'crates/cli/src/main.rs' $client
$listener = Read-Original 'crates/zed/src/zed/open_listener.rs'
$listener = Add-At $listener '    let user_provided_paths = !workspace_paths.is_empty();' ($lf+@'
    let mut open_options = open_options;
    let preview = cfg!(windows)
        && open_options.env.as_ref().is_some_and(|env| {
            env.len() == 1
                && env
                    .get("VEZ_OPEN_PREVIEW")
                    .is_some_and(|value| value == "1")
        });
    if preview {
        open_options.env = None;
    }
'@)
$listener = Add-At $listener '    let mut item_release_futures = Vec::new();' ($lf+@'
    #[cfg(target_os = "windows")]
    if preview {
        // Use the exact item returned by this open, even if focus changes.
        let accepted = workspace
            .update(cx, |multi, window, cx| {
                let [Some(Ok(item))] = items.as_slice() else {
                    return false;
                };
                let Some(editor) = item.act_as::<Editor>(cx) else {
                    return false;
                };
                if !crate::typst_preview::is_typst(&editor, cx) {
                    return false;
                }
                multi.workspace().update(cx, |ws, cx| {
                    crate::typst_preview::open(ws, editor, window, cx);
                });
                true
            })
            .unwrap_or(false);
        if !accepted {
            responses
                .send(CliResponse::Stderr {
                    message: "Cannot open a preview in this window.".into(),
                })
                .log_err();
            errored = true;
        }
    }
'@)
Write-IfDifferent 'crates/zed/src/zed/open_listener.rs' $listener
$manifest = Read-Original 'crates/zed/Cargo.toml'
# Zed already has optional image and tempfile dependencies. Enable them
# for the desktop editor without changing the upstream feature definitions.
$deps = @'
[target.'cfg(any(windows, unix))'.dependencies]
sha2.workspace = true
lsp.workspace = true
dap.workspace = true
task.workspace = true
async-trait.workspace = true
command_palette_hooks.workspace = true
async-tungstenite.workspace = true
base64.workspace = true
image.workspace = true
tempfile.workspace = true
resvg = { version = "=0.49.0", default-features = false, features = ["raster-images"] }
unicode-segmentation.workspace = true
regex = { workspace = true, features = ["unicode"] }
typst-syntax = "=0.15.1"
'@
$manifest = Add-At $manifest "[target.'cfg(target_os = ""windows"")'.dependencies]" ($lf+'raw-window-handle = "0.6"')
$manifest += $lf + $deps + $lf
$main = Read-Original 'crates/zed/src/main.rs'
# Only the update handoff overrides the normal startup preference. Keep Zed's
# own shutdown, serialization, workspace ordering and dirty-buffer policy.
$main = Add-At $main '    user_data_dir: Option<String>,' ($lf+'    #[arg(long, hide = true)]'+$lf+'    vez_restore_session: bool,')
$main = Add-At $main 'mod zed;' ($lf+'static VEZ_RESTORE_SESSION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);')
$main = Add-At $main '    let args = Args::parse();' ($lf+'    VEZ_RESTORE_SESSION.store(args.vez_restore_session, std::sync::atomic::Ordering::Relaxed);')
$restore = @'
    let updating = VEZ_RESTORE_SESSION.swap(false, std::sync::atomic::Ordering::Relaxed);
    if updating {
        restore_behavior = workspace::RestoreOnStartupBehavior::LastSession;
    }
'@
$main = Add-At $main '    if last_session_id.is_none()' ($restore+$lf) -Before
# File-only windows have serialized buffers too. Include them for this
# restart only, without changing recent projects or accepting missing files.
$persist = 'crates/workspace/src/persistence.rs'
$db = Read-Original $persist
$paths = @'
        Self::existing_roots(paths, fs, false).await
    }

    async fn existing_roots(paths: &[PathBuf], fs: &dyn Fs, allow_files_only: bool) -> bool {
'@
$db = Add-At $db 'async fn all_paths_exist_with_a_directory(paths: &[PathBuf], fs: &dyn Fs) -> bool {' ($lf+$paths)
$session = @'
        self.session_locations(last_session_id, last_session_window_stack, fs, false).await
    }

    pub async fn session_locations(
        &self,
        last_session_id: &str,
        last_session_window_stack: Option<Vec<WindowId>>,
        fs: &dyn Fs,
        allow_files_only: bool,
    ) -> Result<Vec<SessionWorkspace>> {
'@
$db = Add-At $db '    ) -> Result<Vec<SessionWorkspace>> {' ($lf+$session)
function Replace-RestoreStep([string]$Body, [string]$Before, [string]$After) {
    if ($Body.IndexOf($Before) -lt 0 -or $Body.IndexOf($Before) -ne $Body.LastIndexOf($Before)) {
        throw "Upstream changed the workspace restore logic: $Before"
    }
    return $Body.Replace($Before, $After)
}
$db = Replace-RestoreStep $db ('        any_dir'+$lf+'    }') ('        allow_files_only || any_dir'+$lf+'    }')
$db = Replace-RestoreStep $db 'paths.is_empty() || Self::all_paths_exist_with_a_directory(paths.paths(), fs).await' 'paths.is_empty() || Self::existing_roots(paths.paths(), fs, allow_files_only).await'
Write-IfDifferent $persist $db
$call = @'
                let mut locations = workspace::last_session_workspace_locations(
                    &db,
                    &last_session_id,
                    last_session_window_stack,
                    app_state.fs.as_ref(),
                )
                .await
'@
$updatedCall = @'
                let mut locations = db.session_locations(
                    &last_session_id,
                    last_session_window_stack,
                    app_state.fs.as_ref(),
                    updating,
                )
                .await
                .log_err()
'@
$main = Replace-RestoreStep $main $call $updatedCall
$main = Add-At $main '    let args = Args::parse();' ($lf+'    #[cfg(target_os = "windows")]'+$lf+'    let args = { let mut args = args; if args.user_data_dir.is_none() { args.user_data_dir = typst_preview::managed_profile(); } args };')
$main = Add-At $main 'mod zed;' ($lf + 'mod typst_preview;')
$main = Replace-RestoreStep $main '        settings::init(cx);' '        typst_preview::init_settings(cx);'
$main = Add-At $main '        svg_preview::init(cx);' ($lf + '        typst_preview::init(cx);')
$toolbarName = 'crates/zed/src/zed/quick_action_bar/preview.rs'
$toolbar = Add-At (Read-Original $toolbarName) '        let preview_target = if let Some(editor) = &editor' ((Get-Content -LiteralPath "$PSScriptRoot/src/toolbar.rs.inc" -Raw) + $lf) -Before
# Load preview shortcuts before the user's keymap. A copied keymap must
# remain byte-for-byte portable back to official Zed.
$previewKeys = @'
  {"context":"Workspace","bindings":{"ctrl-alt-o":"vez::OpenPdfAlternate"}},
  {"context":"Editor && (extension == tex || extension == qmd)","bindings":{"f8":"vez::PreviewSavedDocument"}},
  {"context":"Editor && extension == typ","bindings":{"ctrl-alt-v":"vez::PasteFigure","ctrl-k v":"typst::OpenPreviewToTheSide","f8":"typst::OpenPreviewToTheSide"}},
  {"context":"Editor && (extension == md || extension == markdown || extension == mdwn || extension == mdc || extension == mdx)","bindings":{"ctrl-k v":"markdown::OpenPreviewToTheSide","f8":"markdown::OpenPreviewToTheSide"}}
]
'@
foreach ($platform in 'windows','linux','macos') {
    $keys = "assets/keymaps/default-$platform.json"
    $stock = (Read-Original $keys).TrimEnd()
    if (!$stock.EndsWith(']') -or !$stock.Substring(0,$stock.Length-1).TrimEnd().EndsWith(',')) {
        throw "Unexpected $platform keymap"
    }
    $bindings = if ($platform -eq 'macos') { $previewKeys.Replace('ctrl-', 'cmd-') } else { $previewKeys }
    Write-IfDifferent $keys ($stock.Substring(0,$stock.Length-1) + $bindings + $lf)
}
if (([regex]::Matches((Read-Original 'assets/settings/default.json'), '"lsp": \{')).Count -ne 1) { throw 'Unexpected language server defaults' }
foreach ($entry in @(
    @('crates/release_channel/src/lib.rs','ReleaseChannel::Dev => "Zed Dev"','ReleaseChannel::Dev => "Vez"'),
    @('crates/windows_resources/src/windows_resources.rs','"app-icon-dev.ico", "Zed Dev"','"app-icon-dev.ico", "Vez"')
)) {
    $body=Read-Original $entry[0]
    if(!$body.Contains($entry[1])){ throw "Upstream product name changed in $($entry[0])" }
    $body=$body.Replace($entry[1],$entry[2]).Replace('VALUE "CompanyName", "Zed Industries, Inc.\0"','VALUE "CompanyName", "Nevaseme\0"')
    $body=$body.Replace('"ZedIndustries.Zed.Dev"','"Nevaseme.Vez"').Replace('"Zed-Editor-Dev"','"Nevaseme-Vez"')
    Write-IfDifferent $entry[0] $body
}
# GPUI tints these monochrome vectors. Use the same two pages and three lines
# as the Windows icon, leaving the page cutouts transparent in either theme.
$mark=@'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256">
  <path fill="black" fill-rule="evenodd" d="M128 2a126 126 0 1 0 0 252a126 126 0 1 0 0-252Z M53 64h63v128H53Z M133 64h70v128h-70Z M65 90h39v10H65Z M65 116h39v10H65Z M65 142h39v10H65Z"/>
</svg>
'@
Write-IfDifferent 'assets/images/zed_logo.svg' ($mark+$lf)
foreach($welcome in 'crates/onboarding/src/onboarding.rs','crates/workspace/src/welcome.rs'){
    $body=Read-Original $welcome
    if(!$body.Contains('Welcome to Zed') -or !$body.Contains('VectorName::ZedLogo')){throw "Review branding in $welcome"}
    $body=$body.Replace("The editor for what's next",'Built on Zed')
    Write-IfDifferent $welcome ($body.Replace('Welcome to Zed','Welcome to Vez').Replace('Welcome back to Zed','Welcome back to Vez').Replace('Show the Zed welcome','Show the Vez welcome'))
}
# Use the same module list for patching, source archives and release checks.
$python = if (Get-Command python -ErrorAction Ignore) { 'python' } else { 'python3' }
$modules = @(& $python "$PSScriptRoot/builder/core.py" modules)
if ($LASTEXITCODE -or !$modules.Count) { throw 'Could not load editor modules' }
foreach ($rel in $modules) {
    if ($rel -cnotmatch '^crates/[a-z_]+/src/([a-z0-9_]+\.rs|chemical_names\.tsv)$') { throw "Invalid module $rel" }
    $name = $Matches[1]
    if (Test-Path -LiteralPath "$Source/$rel") { throw "Upstream already has $rel" }
    Write-IfDifferent $rel (Get-Content -LiteralPath "$PSScriptRoot/src/$name" -Raw)
}
Write-IfDifferent 'crates/zed/Cargo.toml' $manifest
Write-IfDifferent 'crates/zed/RELEASE_CHANNEL' ("dev" + $lf)
Write-IfDifferent 'crates/zed/src/main.rs' $main
Write-IfDifferent $toolbarName $toolbar
$mathPatch = Join-Path $PSScriptRoot 'src/markdown.patch'
git -C $Source apply --check $mathPatch
if ($LASTEXITCODE) { throw 'Upstream Markdown changed. Review src/markdown.patch before publishing.' }
git -C $Source apply $mathPatch
if ($LASTEXITCODE) { throw 'Could not apply Markdown preview patch' }
# Extend an already resolved hover only. Do not install a second pointer
# listener, timer, language server or hover request in the editor.
$hoverPath = 'crates/editor/src/hover_popover.rs'
$hover = Read-Original $hoverPath
$bridge = @'
pub type PreviewJump = Task<Option<(lsp::Uri, lsp::Range)>>;
pub struct ReferencePreview(
    pub fn(&Editor, usize, &mut Context<Editor>) -> Option<gpui::AnyView>,
    pub fn(&workspace::Workspace, &project::LanguageServerShowDocumentRequest, &mut Window, &mut Context<workspace::Workspace>) -> Option<PreviewJump>,
);
impl gpui::Global for ReferencePreview {}

pub struct PreviewDoubleClick(
    pub fn(&crate::Editor, &gpui::Context<crate::Editor>) -> Option<Box<dyn FnOnce(&mut gpui::App)>>,
);
impl gpui::Global for PreviewDoubleClick {}

pub struct DoiPaste(pub fn(&crate::Editor, &str, &mut gpui::Window, &mut gpui::Context<crate::Editor>));
impl gpui::Global for DoiPaste {}
pub struct SheetPaste(pub fn(&mut crate::Editor, &str, bool, &mut gpui::Context<crate::Editor>) -> Option<String>, pub fn(&[u8]) -> std::io::Result<Vec<u8>>);
impl gpui::Global for SheetPaste {}

'@
$hover = Add-At $hover ("#[derive(Default)]"+$lf+"pub struct HoverState {") ($bridge+$lf) -Before
$hover = Add-At $hover 'pub struct HoverState {' ($lf+'    reference_preview: Option<gpui::AnyView>,')
$attach = @'
                editor.hover_state.reference_preview = if !info_popovers.is_empty() && !show_debugger_hover_only {
                    let handler = cx.try_global::<ReferencePreview>().map(|h| h.0);
                    handler.and_then(|f| f(editor, offset.0, cx))
                } else { None };
'@
$hover = Add-At $hover '                editor.hover_state.info_popovers = info_popovers;' ($attach+$lf) -Before
$hover = Add-At $hover '    let info_popovers = editor.hover_state.info_popovers.drain(..);' ('    editor.hover_state.reference_preview = None;'+$lf) -Before
$hover = Add-At $hover '        for info_popover in &mut self.info_popovers {' ('        if let Some(view) = &self.reference_preview { elements.push(view.clone().into_any_element()); }'+$lf) -Before
Write-IfDifferent $hoverPath $hover
$mousePath = 'crates/editor/src/element/mouse.rs'
$mouse = Read-Original $mousePath
$mouse = Add-At $mouse '        if let Some(mode) = Editor::columnar_selection_mode(&modifiers, cx) {' ((Get-Content "$PSScriptRoot/src/typst_double_click.rs.inc" -Raw).TrimEnd()+$lf) -Before
$mouse = Add-At $mouse ('        cx.stop_propagation();'+$lf+'    }'+$lf+$lf+'    fn mouse_right_down(') ('        if let Some(reveal) = preview_jump { cx.defer(reveal); }'+$lf) -Before
Write-IfDifferent $mousePath $mouse
$itemsPath = 'crates/editor/src/items.rs'
$items = Add-At (Read-Original $itemsPath) 'impl Item for Editor {' ($lf + (Get-Content "$PSScriptRoot/src/typst_drop.rs.inc" -Raw) + $lf)
# Tinymist 0.15 uses Rust unit arguments for these two DAP requests.
$dapClient='crates/dap/src/client.rs'
$unitArgs='        let serialized_arguments = if matches!(R::COMMAND, "configurationDone" | "threads") && self.binary.arguments.as_slice() == ["dap"] && self.binary.command.as_deref().is_some_and(|p| std::path::Path::new(p).file_name().is_some_and(|n| n.eq_ignore_ascii_case("tinymist.exe"))) { serde_json::Value::Null } else { serialized_arguments };'
Write-IfDifferent $dapClient (Add-At (Read-Original $dapClient) '        let serialized_arguments = serde_json::to_value(arguments)?;' ($lf+$unitArgs))
$clipboardName = 'crates/editor/src/clipboard.rs'
$clipboard = Read-Original $clipboardName
$sheetHook = @'
            if let Some(entry) = item.entries().iter().find_map(|entry| match entry {
                ClipboardEntry::String(s) => Some(s),
                _ => None,
            }) && let Some(hook) = cx.try_global::<crate::hover_popover::SheetPaste>().map(|h|h.0)
                && let Some(code) = hook(self, entry.text(), item.entries().iter().any(|e|matches!(e,ClipboardEntry::Image(_))), cx)
            {
                self.insert(&code, window, cx);
                return;
            }
'@
$clipboard = Add-At $clipboard '            self.paste_item(&item, window, cx);' ($sheetHook+$lf) -Before
$clipboard = Add-At $clipboard '            let is_markdown = {' ((Get-Content "$PSScriptRoot/src/typst_paste.rs.inc" -Raw) + $lf) -Before
$doiHook = @'
        // Keep normal paste and undo, including when lookup fails.
        if let Some(entry) = &clipboard_string
            && let Some(hook) = cx.try_global::<crate::hover_popover::DoiPaste>().map(|h| h.0)
        {
            hook(self, entry.text(), window, cx);
        }
'@
$clipboard = Add-At $clipboard '        match clipboard_string {' ($doiHook+$lf) -Before
$inputName = 'crates/editor/src/input.rs'
$inputBody = Read-Original $inputName
$inputBody = Add-At $inputBody '                            if let Some(comment_delimiter) = maybe!({' ((Get-Content "$PSScriptRoot/src/typst_enter.rs.inc" -Raw).TrimEnd()+$lf) -Before
Write-IfDifferent $inputName $inputBody
Write-IfDifferent $clipboardName $clipboard
$hook = @'
    let mut request = request.clone();
    if !request.external && request.take_focus && request.selection.is_some()
        && let Some(resolve) = cx.try_global::<crate::hover_popover::ReferencePreview>().map(|p|p.1)
        && let Some(task) = resolve(workspace, &request, window, cx)
    {
        return cx.spawn_in(window, async move |ws, cx| {
            let Some((uri, range)) = task.await else {
                request.respond(false);
                return;
            };
            request.uri = uri;
            request.selection = Some(range);
            let result = ws.update_in(cx, |workspace, window, cx|
                show_resolved_document(workspace, request.clone(), window, cx));
            match result {
                Ok(open) => open.await,
                Err(_) => request.respond(false),
            }
        });
    }
    show_resolved_document(workspace, request, window, cx)
}

fn show_resolved_document(
    workspace: &mut Workspace,
    request: LanguageServerShowDocumentRequest,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Task<()> {
'@
$anchor = '    let request = request.clone();'+$lf+'    if request.external {'
$pos = $items.IndexOf($anchor, [StringComparison]::Ordinal)
if ($pos -lt 0 -or $pos -ne $items.LastIndexOf($anchor, [StringComparison]::Ordinal)) { throw 'Unexpected showDocument handler' }
Write-IfDifferent $itemsPath ($items.Replace($anchor, $hook+$lf+'    if request.external {'))
# Register Vez alongside built-in settings for JSON completion and live reload.
$fallible = 'crates/settings_content/src/fallible_options.rs'
Write-IfDifferent $fallible (Add-At (Read-Original $fallible) 'fn recover_deserialization_error(' 'pub(crate) ' -Before)
$content = 'crates/settings_content/src/settings_content.rs'
$body = Add-At (Read-Original $content) 'mod workspace;' ($lf+'mod vez_settings;'+$lf+'pub use vez_settings::*;')
$body = Add-At $body 'pub struct SettingsContent {' ($lf+'    /// Vez editor and document preferences.'+$lf+'    pub vez: Option<Box<VezSettings>>,')
$body = Add-At $body '        call_hierarchy, command_palette, file_finder,' ' vez,'
Write-IfDifferent $content $body
# This importer explicitly constructs every SettingsContent field. VS Code
# has no Vez overrides, so keep the section absent.
$import = 'crates/settings/src/vscode_import.rs'
Write-IfDifferent $import (Add-At (Read-Original $import) '            agent: self.agent_settings_content(),' ('            vez: None,'+$lf) -Before)
$settings='crates/settings_ui/src'
# Localize labels at display time. Menu identities, action names, settings
# paths, workspace names and the contents of the editor stay unchanged.
$ui='crates/ui/src'
Write-IfDifferent "$ui/ui.rs" (Add-At (Read-Original "$ui/ui.rs") 'pub mod prelude;' ($lf+'pub mod vez_i18n;'))
$appMenu='crates/title_bar/src/application_menu.rs'
$body=Read-Original $appMenu
$body=$body.Replace('action_checked_with_disabled(name, action,','action_checked_with_disabled(ui::vez_i18n::label(name), action,')
$body=$body.Replace('                            menu_name,','                            ui::vez_i18n::label(menu_name),')
if(!$body.Contains('label(menu_name)') -or !$body.Contains('label(name), action,')){throw 'Review application menu labels'}
Write-IfDifferent $appMenu $body
# Only wrap hard-coded captions, never strings supplied by a project.
foreach($file in 'crates/project_panel/src/project_panel.rs','crates/workspace/src/pane.rs'){
    $body=Read-Original $file
    if($file -match 'project_panel') {
        $body += $lf + 'pub struct VezExport(pub fn(std::path::PathBuf, &mut Workspace, &mut Window, &mut gpui::Context<Workspace>)); impl gpui::Global for VezExport {}' + $lf
        # Resolve the selection before ContextMenu::build borrows cx mutably.
        $exportPath = @'
            let vez_export_path = (is_local && !is_remote && !is_collab && !is_read_only && !is_dir
                && file_name.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("typ"))
                && ui::vez_i18n::option("context-export"))
                .then(|| worktree.absolutize(&entry.path));
'@
        $body = Add-At $body '            let context_menu = ContextMenu::build(window, cx, |menu, window, cx| {' ($exportPath+$lf) -Before
        $body = Add-At $body '                            .when(self.quick_look_entry(window, cx).is_some(), |menu| {' ((Get-Content "$PSScriptRoot/src/typst_export.rs.inc" -Raw)+$lf) -Before
    }
    $localized=[regex]::Replace($body,'(\.action\(\s*|ContextMenuEntry::new\(\s*|Tooltip::text\(\s*)("[A-Za-z][^"\r\n\\]*")','$1ui::vez_i18n::label($2)')
    if($localized -ceq $body){throw "Review context menus in $file"}
    Write-IfDifferent $file $localized
}
$searchFile='crates/search/src/buffer_search.rs'
$body=Read-Original $searchFile
$searchLabels='Close Search Bar|Collapse All Files|Expand All Files|Replace All Matches|Replace Next Match|Replace with…|Search…|Select All Matches|Select Next Match|Select Previous Match|Toggle Replace|Toggle Search Selection'
$body=[regex]::Replace($body,'"(?:'+$searchLabels+')"','ui::vez_i18n::label($0)')
Write-IfDifferent $searchFile $body
$settingsBody=Add-At (Read-Original "$settings/settings_ui.rs") 'mod page_data;' ($lf+'pub mod typst_features;')
$settingsBody=$settingsBody.Replace('SharedString::new_static(header)', 'SharedString::new_static(ui::vez_i18n::label(*header))')
$settingsBody=$settingsBody.Replace('SharedString::new_static(title)', 'SharedString::new_static(ui::vez_i18n::label(title))')
$settingsBody=$settingsBody.Replace('                                            entry.title,','                                            ui::vez_i18n::label(entry.title),')
$settingsBody=$settingsBody.Replace('Label::new(title).size(LabelSize::Large)', 'Label::new(ui::vez_i18n::label(title)).size(LabelSize::Large)')
$settingsBody=$settingsBody.Replace('Label::new(sub_page_link.title.clone())','Label::new(ui::vez_i18n::label(sub_page_link.title.clone()))')
$settingsBody=$settingsBody.Replace('Label::new(action_link.title.clone())','Label::new(ui::vez_i18n::label(action_link.title.clone()))')
$settingsBody=$settingsBody.Replace('Label::new("No Results")','Label::new(ui::vez_i18n::label("No Results"))')
$settingsBody=$settingsBody.Replace('Label::new("Restricted Mode")','Label::new(ui::vez_i18n::label("Restricted Mode"))')
$settingsBody=$settingsBody.Replace('set_placeholder_text("Search settings…",','set_placeholder_text(ui::vez_i18n::label("Search settings…"),')
$settingsBody=$settingsBody.Replace('Label::new(item).color(Color::Muted)','Label::new(ui::vez_i18n::label(item)).color(Color::Muted)')
$searchAlias=@'
            if ui::vez_i18n::enabled() && let Some(alias) = ui::vez_i18n::japanese(input) {
                fuzzy_match_candidates.push(StringMatchCandidate::new(key_index, alias));
            }
'@
$settingsBody=Add-At $settingsBody '            for word in input.split_ascii_whitespace() {' ($searchAlias+$lf) -Before
Write-IfDifferent "$settings/settings_ui.rs" $settingsBody
$link=@'
            SettingsPageItem::SubPageLink(SubPageLink {
                title: "Vez".into(),
                r#type: Default::default(),
                description: Some("Updates, language, PDF export and preview options".into()),
                search_aliases: &["Typst", "Updates", "Auto Update", "Versions", "Restore", "Live preview", "Dark preview", "Dark mode", "PDF", "GPUI", "Edit PDF", "Draft", "Low RAM", "Japanese UI", "日本語", "自動出力", "保存時", "Export PDF", "On Save", "Tinymist"],
                json_path: None, in_json: false, files: USER | PROJECT,
                render: crate::typst_features::render,
            }),
'@
# Route the existing update action and title bar through the installed updater.
$pages = Add-At (Read-Original "$settings/page_data.rs") '            SettingsPageItem::SectionHeader("General Settings"),' ($lf+$link)
$pages = Add-At $pages '    fn auto_update_section()' ('    #[cfg(not(target_os = "windows"))]'+$lf) -Before
$pages = $pages.Replace('            auto_update_section(),','')
Write-IfDifferent "$settings/page_data.rs" $pages
$auto='crates/auto_update/src/auto_update.rs'
$adapter=@'
pub struct ManagedUpdates {
    pub check: fn(&mut Window, &mut App),
    pub title: fn(&mut App) -> gpui::AnyElement,
}
impl Global for ManagedUpdates {}

'@
$body=Add-At (Read-Original $auto) 'pub fn check(_: &Check, window: &mut Window, cx: &mut App) {' ($adapter+$lf) -Before
$body=Add-At $body 'pub fn check(_: &Check, window: &mut Window, cx: &mut App) {' ($lf+'    if let Some(check) = cx.try_global::<ManagedUpdates>().map(|u| u.check) { return check(window, cx); }')
Write-IfDifferent $auto $body
$title='crates/title_bar/src/update_version.rs'
Write-IfDifferent $title (Add-At (Read-Original $title) '        if self.is_dismissed() {' ('        if let Some(render) = cx.try_global::<auto_update::ManagedUpdates>().map(|u| u.title) { return render(cx); }'+$lf) -Before)
$about='crates/zed/src/zed.rs'
$body=Add-At (Read-Original $about) '            let message: SharedString = format!("{release_channel_name} {version} {debug}").into();' ($lf+'            #[cfg(windows)]'+$lf+'            let message = crate::typst_preview::updates::about(cx).unwrap_or(message);')
$body=$body.Replace('Label::new(self.full_version.clone())','Label::new(format!("Zed {}", self.full_version))')
Write-IfDifferent $about ($body.Replace('title: Some("About Zed".into()),','title: Some("About Vez".into()),'))
$menus='crates/zed/src/zed/app_menus.rs'
$body=(Read-Original $menus).Replace('MenuItem::action("About Zed",','MenuItem::action("About Vez",')
$body=$body.Replace('name: "Zed".into(),','name: "Vez".into(),').Replace('"Quit Zed"','"Quit Vez"').Replace('"Hide Zed"','"Hide Vez"')
$body=$body.Replace('"Email Us..."','"Email Zed..."')
$pdfMenu = '                MenuItem::action(ui::vez_i18n::label(if cx.try_global::<settings_ui::typst_features::Features>().is_some_and(|v| v.pdf_window) { "Open PDF in Tab…" } else { "Open PDF in Separate Window…" }), crate::typst_preview::OpenPdfAlternate),'
$body=Add-At $body '                MenuItem::action("Open File...", workspace::OpenFiles),' ($lf+$pdfMenu)
$body=Add-At $body '                MenuItem::action("Save All", workspace::SaveAll { save_intent: None }),' ($lf+'                crate::typst_preview::typst_menu(),')
# The compact menu shows only the first menu. Keep its entry and
# expose the same action under Help when the Windows menu bar is expanded.
$help=@'
            name: "Help".into(),
            disabled: false,
            items: vec![
'@
$check='                MenuItem::action("Check for Updates", auto_update::Check),'
if (($body.Split([string[]]@($check),[StringSplitOptions]::None)).Length -ne 2) { throw 'Review upstream update menu items' }
$manual = '                crate::typst_preview::manual_menu(),'
$body=Add-At $body $check ($lf+$manual)
Write-IfDifferent $menus (Add-At $body ($help.Replace([string][char]13,'')) ($lf+$manual+$lf+$check))
Write-Host "Applied Typst and Markdown previews to $Source"
if ($env:OS -eq 'Windows_NT') {
    & "$PSScriptRoot\builder\DrawIcon.ps1" -IconPath "$Source\crates\zed\resources\windows\app-icon-dev.ico" -PngPath "$Source\crates\zed\resources\app-icon-dev.png"
}
