// SPDX-License-Identifier: GPL-3.0-or-later
#if TEST
// Linked only into the fixture executable. Real forms, events and document
// logic, with deterministic file pickers, nested prompts and clipboard.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Windows.Forms;
using W=System.Windows;
using WC=System.Windows.Controls;

namespace TypstTools {
    internal class Form:System.Windows.Forms.Form {
        protected override bool ShowWithoutActivation {get{return true;}}
        internal static string Next;
        public new DialogResult ShowDialog(){
            var choice=Next;Next=null;
            if(choice==null)throw new Exception("Unexpected modal form: "+Text);
            ButtonTests.Open(this);
            ButtonTests.Press(this,choice);
            return DialogResult;
        }
    }
    internal class OpenFileDialog:IDisposable {
        public string InitialDirectory,FileName,Filter,Title,DefaultExt;
        public bool RestoreDirectory;
        public static string Next;
        public DialogResult ShowDialog(IWin32Window owner=null){
            if(Next==null)throw new Exception("Unexpected file picker: "+Filter);
            FileName=Next;Next=null;
            return FileName==""?DialogResult.Cancel:DialogResult.OK;
        }
        public void Dispose(){}
    }
    internal sealed class SaveFileDialog:OpenFileDialog {}
    internal sealed class ColorDialog:IDisposable {
        public Color Color {get{return Color.Teal;}}
        public DialogResult ShowDialog(){return DialogResult.OK;}
        public void Dispose(){}
    }
    internal static class Clipboard {
        static string text="";
        public static bool ContainsText(){return text.Length!=0;}
        public static string GetText(){return text;}
        public static void SetText(string value){text=value;}
        public static Image GetImage(){throw new Exception("Unexpected clipboard image");}
    }
    internal static class MessageBox {
        // Turn errors normally caught by ToolForm.Safe into test failures.
        public static DialogResult Show(params object[] args){
            if(args.Contains(MessageBoxButtons.OKCancel))return DialogResult.OK;
            throw new Exception("Unexpected prompt: "+String.Join(" ",args));
        }
    }
    internal static class ButtonTests {
        static readonly HashSet<string> seen=new HashSet<string>(),pressed=new HashSet<string>();
        static void Check(bool ok,string why){if(!ok)throw new Exception(why);}
        static IEnumerable<T> All<T>(Control parent) where T:Control {
            foreach(Control c in parent.Controls){
                if(c is T)yield return (T)c;
                foreach(var child in All<T>(c))yield return child;
            }
        }
        static string Key(Control c,Button b){return c.GetType().Name+"/"+b.Text;}
        internal static void Open(Form f){
            f.ShowInTaskbar=false;f.Opacity=0;f.Visible=true;
            Application.DoEvents();
            foreach(var button in All<Button>(f))seen.Add(Key(f,button));
        }
        internal static void Press(Form f,params string[] names){
            foreach(string text in names){
                var b=All<Button>(f).Single(x=>x.Text==text);
                string key=Key(f,b);
                Check(b.CanSelect,key+" unavailable (visible="+b.Visible+", enabled="+b.Enabled+")");
                bool called=false;
                b.Click+=(s,e)=>called=true;
                try{b.PerformClick();Application.DoEvents();}
                catch(Exception e){throw new Exception(key,e);}
                Check(called,key+" ignored");
                pressed.Add(key);
            }
        }
        static T Make<T>(Type type,params object[] args){
            return (T)Activator.CreateInstance(type,BindingFlags.Public|BindingFlags.NonPublic|BindingFlags.Instance,null,args,null);
        }
        static ToolForm Nested(Type parent,string name,object data){
            return Make<ToolForm>(parent.GetNestedType(name,BindingFlags.NonPublic),data);
        }
        static void Cancel(ToolForm f){
            Press(f,"キャンセル");
            Check(!f.Visible&&f.Result=="","Cancellation must not return an edit");
        }
        static void TablesAndImages(Writing w,string image){
            string csv=Path.Combine(w.root,"sample.csv"),output=Path.Combine(w.root,"out.typ");
            File.WriteAllText(csv,"A,B,C\n1,2,3\n4,5,6");
            using(var f=new TableForm(w.root)){
                Open(f);
                OpenFileDialog.Next=csv;
                Press(f,"CSV / TSV を開く");
                var grid=All<DataGridView>(f).Single();
                int cols=grid.ColumnCount,rows=grid.RowCount;
                Press(f,"＋ 列");Check(grid.ColumnCount==cols+1,"Insert column");
                grid.CurrentCell=grid[cols,0];
                Press(f,"列を削除","行を挿入");
                Check(grid.ColumnCount==cols&&grid.RowCount==rows+1,"Delete column, insert row");
                grid.CurrentCell=grid[0,0];Clipboard.SetText("sample\tvalue");
                Press(f,"貼り付け","行列を入れ替え","Typst をコピー");
                Check(Clipboard.GetText().Contains("sample"),"Table paste and copy");
                SaveFileDialog.Next=output;Press(f,".typ に保存","原稿に挿入");
                Check(f.Result==File.ReadAllText(output)&&f.Result==Clipboard.GetText(),"Saved table");
            }
            var model=new GridEdit{rows=new List<string[]>{new[]{"A","B"},new[]{"1",""}}};
            using(var f=new TableForm(w.root,model)){
                Open(f);
                var grid=All<DataGridView>(f).Single();
                grid.ClearSelection();grid[0,1].Selected=true;grid[1,1].Selected=true;
                Press(f,"Header color","Merge selection");
                Check(model.merges.Count==1&&model.fill=="008080","Merge and color");
                Press(f,"Clear merges");Check(model.merges.Count==0,"Clear merges");
                Cancel(f);
            }
            using(var f=new ImageForm(w.file,w.root)){
                OpenFileDialog.Next="";Open(f);
                OpenFileDialog.Next=image;Press(f,"画像を開く");
                SaveFileDialog.Next=Path.Combine(w.root,"small.png");Press(f,"別名で保存");
                Check(File.Exists(Path.Combine(w.root,"small.png")),"Save image");
                SaveFileDialog.Next=Path.Combine(w.root,"inline.png");Press(f,"別名で保存して挿入");
                Check(f.Result.Contains("inline.png"),"Insert image");
            }
            using(var f=new ImageForm(w.file,w.root)){OpenFileDialog.Next="";Open(f);Cancel(f);}
        }
        internal static void Run(string root,string pdf,string image){
            // Pump a real WinForms loop. DoEvents alone uninstalls the UI
            // synchronization context between dialogs on .NET Framework.
            bool previous=Control.CheckForIllegalCrossThreadCalls;
            Exception failure=null;
            using(var loop=new ApplicationContext()){
                EventHandler start=null;
                start=(s,e)=>{
                    Application.Idle-=start;
                    try{RunButtons(root,pdf,image);}
                    catch(Exception ex){failure=ex;}
                    finally{loop.ExitThread();}
                };
                Control.CheckForIllegalCrossThreadCalls=true;
                Application.Idle+=start;
                try{Application.Run(loop);}
                finally{Application.Idle-=start;Control.CheckForIllegalCrossThreadCalls=previous;}
            }
            if(failure!=null)throw new Exception("Tool controls",failure);
        }
        static void CheckResearch(Writing w){
            Action<string,Func<bool>> wait=(step,ok)=>{
                var timer=Stopwatch.StartNew();
                while(!ok()&&timer.ElapsedMilliseconds<5000){Application.DoEvents();System.Threading.Thread.Sleep(10);}
                Check(ok(),"Research operation did not complete: "+step);
            };
            string csv=Path.Combine(w.root,"test-research.csv");
            File.WriteAllText(csv,"x,y\n0,1\n1,3\n2,5\n");
            foreach(bool ja in new[]{false,true}){
                var sample=new Writing{file=w.file,root=w.root,text="x^2",end=3,japanese=ja};
                bool installed=false;int checks=0;
                string run=ja?"実行":"Run",picture=ja?"図を挿入":"Insert figure",table=ja?"表を挿入":"Insert table";
                string formula=ja?"数式を挿入":"Insert math",close=ja?"閉じる":"Close",browse=ja?"ファイルを開く…":"Open file…";
                Func<ResearchForm> make=()=>new ResearchForm(sample){
                    Installed=k=>{checks++;return installed;},Present=k=>installed,
                    Install=(k,report,token)=>{report(k.Id);installed=true;},Uninstall=k=>installed=false,
                    Execute=(k,r,t)=>new ResearchKit.Result{
                        svg="<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",math=k.Id=="algebra"?"$ 2 x $":null,
                        rows=new[]{new[]{"R²","1"}},text=r.mode}
                };
                using(var f=make()){
                    Open(f);
                    Check(checks==1&&f.Tool.SelectedIndex==2,"Initial research tool check");
                    for(int i=0;i<ResearchKit.All.Length;i++){
                        int before=checks;
                        f.Tool.SelectedIndex=i;
                        Check(f.ActionBox.Items.Count==ResearchKit.All[i].Modes.Length,"Operation count");
                        for(int j=0;j<f.ActionBox.Items.Count;j++)f.ActionBox.SelectedIndex=j;
                        Check(checks==before+1,"Check installation once per tool, not per operation");
                    }
                    f.Tool.SelectedIndex=2;
                    Press(f,ja?"追加…":"Install…");
                    wait(ja?"Install (ja)":"Install",()=>All<Button>(f).Single(b=>b.Text==run).Enabled);
                    Press(f,run);
                    wait(formula,()=>All<Button>(f).Single(b=>b.Text==formula).Enabled);
                    Press(f,formula);
                    Check(f.Result.Contains("2 x"),"Insert calculation");
                }
                // Explicit catalog choices override inference from a selection.
                foreach(var kit in ResearchKit.All){
                    sample.feature=kit.Id;
                    using(var f=make()){
                        Check(f.Tool.SelectedIndex==Array.IndexOf(ResearchKit.All,kit),"Catalog route "+kit.Id);
                    }
                }
                sample.feature=null;
                sample.research=ResearchKit.All.ToDictionary(k=>k.Id,k=>true);
                sample.keepInputs=true;
                sample.inputs=new ResearchKit.Request{mode="linear",data="x,y,sd\n1,2,1\n2,4,2",sigma="sd",x="x",y="y"};
                using(var f=make()){
                    Open(f);
                    Check(f.Tool.SelectedIndex==1&&f.ActionBox.SelectedIndex==0,"Restore regression");
                    Check(All<TextBox>(f).Any(b=>b.Text=="sd"),"Restore uncertainty column");
                    Check(!All<Button>(f).Single(b=>b.Text==table).Enabled,"Restoring inputs must not execute");
                    Press(f,run);wait(table,()=>All<Button>(f).Single(b=>b.Text==table).Enabled);
                    Press(f,table);
                    var restored=Writing.Json.Deserialize<Writing>(f.Result);
                    Check(restored.inputs.sigma=="sd"&&restored.inputs.mode=="linear"&&restored.end==3,"Keep calculation");
                }
                sample.keepInputs=false;sample.inputs=null;
                foreach(string action in new[]{picture,table}){
                    using(var f=make()){
                        Open(f);f.Tool.SelectedIndex=0;
                        Press(f,ja?"クリア":"Clear");
                        OpenFileDialog.Next=csv;Press(f,browse);
                        Check(All<TextBox>(f).Any(b=>b.Text.StartsWith("x,y\r\n")),"Imported row breaks");
                        if(action==table)f.Tool.SelectedIndex=1;
                        Press(f,run);wait(action,()=>All<Button>(f).Single(b=>b.Text==action).Enabled);
                        Press(f,action);
                        Check(f.Result.Contains(action==table?"#table":"#image"),"Research insert");
                    }
                }
                using(var f=make()){
                    Open(f);var on=All<CheckBox>(f).Single(b=>b.Text==(ja?"有効":"Enabled"));on.Checked=false;
                    Check(installed&&!All<Button>(f).Single(b=>b.Text==run).Enabled,"Off keeps libraries");
                    on.Checked=true;Press(f,ja?"ファイルを削除…":"Remove files…");
                    wait("Remove",()=>!on.Checked&&on.Enabled);
                    Check(!installed,"Research files removed");
                    Press(f,close);
                }
            }
        }
        static void CheckChemistry(Writing w){
            var item=new Molecule{Input="CCO"};
            Func<Molecule,string,System.Threading.CancellationToken,byte[]> draw=(value,format,cancel)=>{
                if(format=="svg")return Program.Utf8.GetBytes("<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>");
                using(var bitmap=new Bitmap(120,90))
                using(var memory=new MemoryStream()){
                    bitmap.Save(memory,System.Drawing.Imaging.ImageFormat.Png);
                    return memory.ToArray();
                }
            };
            Action<Func<bool>> wait=ok=>{
                var timer=Stopwatch.StartNew();
                while(!ok()&&timer.ElapsedMilliseconds<5000){Application.DoEvents();System.Threading.Thread.Sleep(12);}
                Check(ok(),"Chemistry controls not ready");
            };
            using(var f=new ChemistryForm(w,item,false){Render=draw}){
                Open(f);
                f.Input.Text="xylene";
                Form.Next="Choose";Press(f,"Isomer…");
                Check(f.Input.Text=="o-xylene","Select isomer");
                f.Input.Text="ethanol";
                f.Search=(name,token)=>System.Threading.Tasks.Task.FromResult(new[]{
                    new ChemicalNames.Hit{CID=702,Title="Ethanol",SMILES="CCO",MolecularFormula="C2H6O"}});
                Form.Next="Choose";Press(f,"PubChem…");
                Check(f.Input.Text=="CCO","Confirm PubChem result");
                Form.Next="Close";Press(f,"RDKit…");
                f.Kind.SelectedIndex=3;
                f.Input.Text="CCO>>CC=O";
                wait(()=>((Button)f.AcceptButton).Enabled);
                Press(f,"Insert");Check(f.Result.Contains("reaction"),"Insert reaction");
            }
            using(var f=new ChemistryForm(w,item,false){Render=draw}){
                Open(f);Press(f,"Cancel");Check(f.Result=="","Chemistry cancel");
            }
            var q=new Writing{file=w.file,root=w.root,text="CCO",end=3,japanese=true};
            using(var f=new ChemistryForm(q,item,false){Render=draw}){
                Open(f);f.Svg.Checked=true;
                wait(()=>((Button)f.AcceptButton).Enabled);
                Press(f,"置換");
                wait(()=>!f.Visible);
                Check(f.Result.Contains("structure-"),"Replace with SVG");
            }
            using(var f=new ChemistryForm(q,item,false){Render=draw}){
                Open(f);
                f.Input.Text="キシレン";Form.Next="選択";Press(f,"異性体…");
                Form.Next="閉じる";Press(f,"RDKit…");Cancel(f);
            }
            foreach(var source in new[]{w,q}){
                bool ja=source.japanese,installed=false;
                Func<RdkitForm> advanced=()=>new RdkitForm(source,item){
                    Installed=()=>installed,HasFiles=()=>installed,
                    Install=(report,token)=>{report(1);installed=true;},Remove=()=>installed=false,
                    Evaluate=(smiles,color,token)=>new Rdkit.Result{
                        png=Convert.ToBase64String(draw(item,"png",token)),svg=Convert.ToBase64String(draw(item,"svg",token)),
                        fields=new[]{"C2H6O","46.069","46.04186","0.00","20.23","1","1",smiles}}
                };
                string run=ja?"計算":"Calculate",picture=ja?"SVG を挿入":"Insert SVG",table=ja?"表を挿入":"Insert table";
                using(var f=advanced()){
                    Open(f);Press(f,ja?"RDKit を追加…":"Install RDKit…");
                    wait(()=>source.rdkit&&((Button)f.AcceptButton).Enabled);
                    var check=All<CheckBox>(f).Single(b=>b.Text==(ja?"RDKit を使用":"Use RDKit"));check.Checked=false;
                    Check(installed&&!source.rdkit&&!((Button)f.AcceptButton).Enabled,"Disable keeps packages");
                    check.Checked=true;
                    Check(((Button)f.AcceptButton).Enabled,"calculate after enabling");
                    Press(f,run);wait(()=>All<Button>(f).Any(b=>b.Text==picture&&b.Enabled));
                    Press(f,picture);Check(f.Result.Contains("structure-"),"RDKit SVG");
                }
                bool previouslyKept=source.keepInputs;
                source.keepInputs=true;
                using(var f=advanced()){
                    Open(f);Check(((Button)f.AcceptButton).Enabled,"calculate on reopen. installed "+installed+" enabled "+source.rdkit+" name "+item.Input);Press(f,run);wait(()=>All<Button>(f).Any(b=>b.Text==table&&b.Enabled));
                    All<CheckBox>(f).Single(b=>b.Text==(ja?"入力を原稿のコメントに残す":"Include input as source comments")).Checked=true;
                    Press(f,table);Check(f.Result.Contains("C2H6O"),"RDKit table");
                    Check(f.Result.Contains("\"mode\":\"rdkit\"")&&f.Result.Contains("\"data\":\"CCO\""),"RDKit retained input");
                }
                source.keepInputs=previouslyKept;
                using(var f=advanced()){
                    Open(f);Press(f,ja?"追加ファイルを削除…":"Remove files…");
                    wait(()=>!source.rdkit);Check(!installed,"RDKit removal");
                    Press(f,ja?"閉じる":"Close");
                }
            }
        }
        static void WritingButtons(Writing w,string pdf){
            string bib=Path.Combine(w.root,"refs.bib");
            File.WriteAllText(bib,"@article{sample, title={First}, author={Roe}, year={2020}}");
            File.Copy(pdf,Path.Combine(w.root,"sample.pdf"));
            using(var f=new Library(w)){
                Open(f);OpenFileDialog.Next=bib;
                foreach(string name in new[]{"DOI / arXiv","Zotero"}){
                    All<TextBox>(f).Single().Clear();
                    Press(f,name);
                }
                Press(f,"Import .bib","Cite");
                Check(f.Result.Contains("@sample"),"Citation");
            }
            using(var f=new Library(w)){Open(f);Press(f,"Open PDF");Check(f.Result.Contains("sample.pdf"),"Cited PDF");}
            using(var f=new Library(w)){Open(f);Press(f,"Insert bibliography");Check(f.Result.Contains("refs.bib"),"Bibliography");}
            using(var f=new Library(w)){Open(f);Cancel(f);}
            using(var f=new Writing.Picker("Writing tools",new[]{"Citations","Check spelling"})){
                Open(f);Press(f,"Choose");Check(f.Result=="Citations","Choose tool");
            }
            using(var f=new Writing.Picker("Writing tools",new[]{"Check spelling"})){Open(f);Cancel(f);}
            Form.Next="OK";Check(Writing.Ask("Prompt","test")=="test","Accept prompt");
            Form.Next="Cancel";Check(Writing.Ask("Prompt","test")==null,"Cancel prompt");
            using(var f=Nested(typeof(Documents),"FileList",w)){
                Open(f);var target=Path.Combine(w.root,"paper.zip");SaveFileDialog.Next=target;
                Press(f,"Select all","Save ZIP…");Check(File.Exists(target),"Save ZIP");
            }
            using(var f=Nested(typeof(Documents),"FileList",w)){Open(f);Cancel(f);}
            File.WriteAllText(Path.Combine(w.root,"details.md"),"## Details");
            using(var f=new Notes(w)){
                Open(f);Form.Next="Choose";
                Press(f,"Heading","Bold","Italic","Code","Link note","Apply");
                Check(f.Result.Contains("details.md"),"Insert link");
            }
            using(var f=new Notes(w)){Open(f);Cancel(f);}
            w.start=2;w.end=7;
            using(var f=new Review(w)){
                Open(f);Press(f,"New");
                All<CheckBox>(f).Single().Checked=true;
                var panel=All<TableLayoutPanel>(f).Single();
                panel.GetControlFromPosition(1,1).Text="Review";
                panel.GetControlFromPosition(1,2).Text="Study";
                Press(f,"Save comment","Apply to editor");Check(f.Result.Contains("Study"),"Apply suggestion");
            }
            using(var f=new Review(w)){
                Open(f);var list=All<ListBox>(f).Single();list.SelectedIndex=0;
                Press(f,"Reject / Resolve");Check(list.Items.Count==0,"Resolve");Cancel(f);
            }
        }
        static void Spelling(Writing w){
            // Apply is the one WPF tool button. Drive the real modal window
            // once it loads, including the handler that returns the edit.
            W.EventManager.RegisterClassHandler(typeof(W.Window),W.FrameworkElement.LoadedEvent,
                new W.RoutedEventHandler((sender,args)=>{
                    var window=(W.Window)sender;
                    if(args.OriginalSource!=window||!window.Title.StartsWith("Spelling"))return;
                    window.Opacity=0;
                    var panel=(WC.DockPanel)window.Content;
                    var button=panel.Children.OfType<WC.Button>().Single();
                    panel.Children.OfType<WC.TextBox>().Single().Text="Revised";
                    button.RaiseEvent(new W.RoutedEventArgs(WC.Button.ClickEvent));
                    pressed.Add("Spelling/"+button.Content);
                }));
            Form.Next="Choose";
            Check(Review.Start(w,"spell").Contains("Revised"),"Apply spelling change");
        }
        static void Reading(string pdf){
            using(var book=new NativePdf.Book(pdf)){
                var data=new Writing{file=pdf,page=1,notes=new[]{"note"},pages=new[]{1}};
                using(var f=Make<PdfNavigation>(typeof(PdfNavigation),book,data)){
                    Open(f);Press(f,"›","‹","Check layout","Go to page");
                    Check(f.Result.Contains("\"page\":1"),"Page jump");
                }
                using(var f=Make<PdfNavigation>(typeof(PdfNavigation),book,data)){
                    Open(f);All<ListBox>(f).Single(l=>l.Items.Contains("note")).SelectedIndex=0;
                    Press(f,"Remove highlight");Check(f.Result.Contains("\"remove\":0"),"Remove highlight");
                }
                using(var f=Make<PdfNavigation>(typeof(PdfNavigation),book,data)){Open(f);Cancel(f);}
            }
            using(var f=new Reader(pdf,false)){
                Open(f);All<TextBox>(f).Single().Text="Second";Clipboard.SetText("");
                Press(f,"Next ›","‹ Previous","−","+","Fit","Find next","Copy page text","Reload","Full screen");
                Check(Clipboard.GetText().Contains("Second"),"Reader search and copy");
            }
            bool rebuilt=false;
            using(var f=new Reader(pdf,false,()=>rebuilt=true)){
                Open(f);Press(f,"Recompile");
                var timer=Stopwatch.StartNew();
                while(timer.ElapsedMilliseconds<5000&&!All<Button>(f).First().Enabled){
                    System.Threading.Thread.Sleep(10);Application.DoEvents();
                }
                Check(rebuilt&&All<Button>(f).First().Enabled,"Recompile completion");
            }
        }
        static void RunButtons(string root,string pdf,string image){
            var folder=Directory.CreateDirectory(Path.Combine(root,"buttons")).FullName;
            var w=new Writing{root=folder,file=Path.Combine(folder,"paper.typ"),text="= Paper\n\nFirst paragraph."};
            File.WriteAllText(w.file,w.text);
            TablesAndImages(w,image);
            CheckChemistry(w);
            CheckResearch(w);
            WritingButtons(w,pdf);
            Spelling(w);
            Reading(pdf);
            Check(OpenFileDialog.Next==null&&Form.Next==null,"Unused dialog input");
            seen.ExceptWith(pressed);
            Check(seen.Count==0,"Untested buttons: "+String.Join(", ",seen));
            Check(File.ReadAllText(w.file)==w.text,"Changed source");
            Console.WriteLine("PASS {0} distinct tool buttons",pressed.Count);
        }
    }
}
#endif
