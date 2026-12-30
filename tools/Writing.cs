// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.RegularExpressions;
using System.Web.Script.Serialization;
using System.Windows.Forms;

namespace TypstTools {
    // Helpers serve one request per process. Reuse the same font and input
    // choices for saved PDFs, image export and drafts.
    internal sealed class Compilation {
        public string[] fonts {get;set;}
        public bool? system {get;set;}
        public Dictionary<string,string> inputs {get;set;}
        internal static Compilation Current;
        internal static string Arguments(string root){
            if(Current==null){
                var raw=Environment.GetEnvironmentVariable("VEZ_COMPILE_OPTIONS");
                Current=String.IsNullOrEmpty(raw)?new Compilation():Writing.Json.Deserialize<Compilation>(raw)??new Compilation();
            }
            var cmd=new StringBuilder();
            if(Current.system==false)cmd.Append(" --ignore-system-fonts");
            foreach(string entry in Current.fonts??new string[0]){
                if(String.IsNullOrWhiteSpace(entry))continue;
                var folder=entry.Replace("$root",root);
                if(!Path.IsPathRooted(folder))folder=Path.GetFullPath(Path.Combine(root,folder));
                cmd.Append(" --font-path ").Append(Program.QuoteArg(Program.LocalPath(folder)));
            }
            if(Current.inputs!=null)foreach(var item in Current.inputs){
                Program.Check(!item.Key.Contains("="),"Invalid input");
                cmd.Append(" --input ").Append(Program.QuoteArg(item.Key+"="+item.Value));
            }
            return cmd.ToString();
        }
    }

    // All positions on this side are UTF-16. The editor consumes UTF-8 byte ranges.
    internal sealed class Writing {
        public string file,root,main;
        public string chemistryFolder {get;set;}
        public Dictionary<string,bool> research {get;set;}
        public string feature {get;set;}
        public bool keepInputs {get;set;}
        public ResearchKit.Request inputs {get;set;}
        public bool rdkit {get;set;}
        public bool chemistryAtRoot {get;set;}
        public string bibliographyStyle {get;set;}
        public Compilation compiler {get;set;}
        public string layoutToken {get;set;}
        public object[] rows {get;set;}
        public int page {get;set;}
        public string fileStamp {get;set;}
        public string owner {get;set;}
        public bool generated {get;set;}
        public NativePdf.Mark[] marks {get;set;}
        public int[] previous {get;set;}
        public string[] notes {get;set;}
        public int[] pages {get;set;}
        public bool japanese {get;set;}
        public string text {get;set;}
        public int start {get;set;}
        public int end {get;set;}
        public bool dirty {get;set;}
        public string[] dirtyFiles;
        internal static JavaScriptSerializer Json {get{return new JavaScriptSerializer{MaxJsonLength=64*1024*1024,RecursionLimit=30};}}
        internal string Dir {get{return Path.GetDirectoryName(file);}}
        internal string Selected {get{return text.Substring(start,end-start);}}
        internal string Extension {get{return Path.GetExtension(file).ToLowerInvariant();}}
        internal string Edit(int from,int to,string replacement,string chemistry=null){
            Program.Check(from>=0&&from<=to&&to<=text.Length&&
                (from==text.Length||!Char.IsLowSurrogate(text[from]))&&
                (to==text.Length||!Char.IsLowSurrogate(text[to])),"Invalid edit.");
            replacement=replacement.Replace("\r\n","\n");
            // Leave unchanged text outside the undo range, including anchors for other cursors.
            int i=0,j=0;
            while(from+i<to&&i<replacement.Length&&text[from+i]==replacement[i])i++;
            if(i>0&&Char.IsHighSurrogate(replacement[i-1]))i--;
            while(to-j>from+i&&replacement.Length-j>i&&text[to-1-j]==replacement[replacement.Length-j-1])j++;
            if(j>0&&Char.IsLowSurrogate(replacement[replacement.Length-j]))j--;
            if(i+j==replacement.Length&&to-from==i+j)return null;
            int offset=Program.Utf8.GetByteCount(text.Substring(0,from+i));
            int length=Program.Utf8.GetByteCount(text.Substring(from+i,to-j-from-i));
            var change=replacement.Substring(i,replacement.Length-i-j);
            if(chemistry!=null)return Json.Serialize(new {start=offset,end=offset+length,text=change,chemistry});
            return Json.Serialize(new {start=offset,end=offset+length,text=change});
        }
        internal string Insert(string s){return Edit(start,end,s);}
        internal string InsertCalculation(string output,ResearchKit.Request request){
            if(!keepInputs||request==null||request.file!=null)return Insert(output);
            // Keep whole-line boundaries. The editor wraps inputs and output as a single edit.
            return Json.Serialize(new {
                start=Program.Utf8.GetByteCount(text.Substring(0,start)),
                end=Program.Utf8.GetByteCount(text.Substring(0,end)),
                text=output.Replace("\r\n","\n"), inputs=request
            });
        }
        internal static string Open(string file){return Json.Serialize(new {open=file});}
        internal bool IsDirty(string name){
            return (dirtyFiles??new string[0]).Contains(name,StringComparer.OrdinalIgnoreCase);
        }
        internal static bool Confirm(string message){
            return MessageBox.Show(message,"Vez",MessageBoxButtons.OKCancel,MessageBoxIcon.Question,
                MessageBoxDefaultButton.Button2)==DialogResult.OK;
        }
        internal static void Info(string message){MessageBox.Show(message,"Vez",MessageBoxButtons.OK,MessageBoxIcon.Information);}
        internal static string Ask(string title,string initial){
            using(var f=new Form{Text=title,StartPosition=FormStartPosition.CenterScreen,ClientSize=new Size(530,96),
                    AutoScaleMode=AutoScaleMode.Font,MinimizeBox=false,MaximizeBox=false,FormBorderStyle=FormBorderStyle.FixedDialog}){
                var field=new TextBox{Left=12,Top=12,Width=504,Text=initial,MaxLength=2048};
                var ok=new Button{Text="OK",Top=50,Left=322,Width=92,Height=30,DialogResult=DialogResult.OK};
                var cancel=new Button{Text="Cancel",Top=50,Left=424,Width=92,Height=30,DialogResult=DialogResult.Cancel};
                f.Controls.AddRange(new Control[]{field,ok,cancel});f.AcceptButton=ok;f.CancelButton=cancel;
                return f.ShowDialog()==DialogResult.OK?field.Text.Trim():null;
            }
        }
        internal static string Pick(string title,IEnumerable<string> items){return Pick(title,items,false);}
        internal static string Pick(string title,IEnumerable<string> items,bool ja){
            using(var f=new Picker(title,items,ja))return f.ShowDialog()==DialogResult.OK?f.Result:null;
        }
        internal sealed class Picker:ToolForm {
            readonly ListBox rows=new ListBox{Dock=DockStyle.Fill,IntegralHeight=false,HorizontalScrollbar=true};
            public Picker(string title,IEnumerable<string> items,bool ja=false):base(title){
                var all=items.ToArray();
                var search=new TextBox{Width=360};
                TopBar.Controls.Add(Caption(ja?"絞り込み":"Filter"));TopBar.Controls.Add(search);Body.Controls.Add(rows);
                Action filter=()=>{rows.BeginUpdate();rows.Items.Clear();
                    rows.Items.AddRange(all.Where(s=>s.IndexOf(search.Text,StringComparison.OrdinalIgnoreCase)>=0).ToArray());
                    if(rows.Items.Count>0)rows.SelectedIndex=0;rows.EndUpdate();};
                search.TextChanged+=(s,e)=>filter();filter();Shown+=(s,e)=>search.Focus();
                Action accept=()=>{if(rows.SelectedItem!=null)Done((string)rows.SelectedItem);};
                AcceptButton=Add(Footer,ja?"選択":"Choose",accept,true);rows.DoubleClick+=(s,e)=>accept();
                search.KeyDown+=(s,e)=>{if(e.KeyCode==Keys.Down)rows.Focus();};
            }
        }
        internal string Relative(string path){
            var uri=new Uri(Program.Prefix(Dir)).MakeRelativeUri(new Uri(path));
            return Uri.UnescapeDataString(uri.ToString());
        }
        internal string Resolve(string parent,string name){
            Program.Check(!String.IsNullOrWhiteSpace(name)&&!name.Contains(":")&&!name.Contains("\\")&&!name.StartsWith("//"),"Invalid project path.");
            string result=Path.GetFullPath(Path.Combine(name.StartsWith("/")?root:parent,name.TrimStart('/')));
            Program.CheckPath(root,result);return result;
        }
        internal static string Read(string path,int max=8388608){
            Program.Check(new FileInfo(path).Length<=max,"File too large for this tool.");
            return File.ReadAllText(path,Program.Utf8).Replace("\r\n","\n");
        }
        internal static void Create(string path,string content){
            using(var fs=new FileStream(path,FileMode.CreateNew,FileAccess.Write,FileShare.None))
            using(var w=new StreamWriter(fs,Program.Utf8))w.Write(content);
        }
        internal static void Replace(string path,string value){
            string part=path+"."+Guid.NewGuid().ToString("N")+".tmp";
            try{Create(part,value);if(File.Exists(path))File.Replace(part,path,null);else File.Move(part,path);}
            finally{if(File.Exists(part))File.Delete(part);}
        }
        internal IEnumerable<string> Files(string pattern){
            var todo=new Stack<string>();todo.Push(root);int count=0;
            while(todo.Count>0){
                var dir=todo.Pop();
                foreach(var path in Directory.EnumerateFileSystemEntries(dir)){
                    Program.Check(++count<=20000,"Select a smaller project folder.");
                    string name=Path.GetFileName(path);
                    if(name.StartsWith(".")||name=="node_modules"||name=="target"||name=="build")continue;
                    var at=File.GetAttributes(path);
                    if((at&(FileAttributes.Hidden|FileAttributes.ReparsePoint))!=0)continue;
                    if((at&FileAttributes.Directory)!=0)todo.Push(path);
                    else if(Regex.IsMatch(name,pattern,RegexOptions.IgnoreCase))yield return path;
                }
            }
        }
        internal Dictionary<string,string> Chapters(){
            var result=new Dictionary<string,string>(StringComparer.OrdinalIgnoreCase);
            var todo=new Stack<string>();todo.Push(main??file);
            int left=16*1024*1024;
            while(todo.Count>0){
                string name=todo.Pop();if(result.ContainsKey(name))continue;
                Program.Check(result.Count<128,"Too many chapters.");
                string s=name.Equals(file,StringComparison.OrdinalIgnoreCase)?text:Read(name);
                left-=s.Length;Program.Check(left>=0,"Document is too large.");
                result.Add(name,s);
                foreach(Match m in Regex.Matches(s,@"(?m)^[^/\n]*?#include\s+""([^""]+\.typ)""")){
                    string child=Resolve(Path.GetDirectoryName(name),m.Groups[1].Value);
                    if(File.Exists(child))todo.Push(child);
                }
            }
            if(!result.ContainsKey(file))result[file]=text;
            return result;
        }
        internal string Execute(string mode){
            if(compiler!=null)Compilation.Current=compiler;
            if(mode=="pdf-copy"||mode=="pdf-embed")return NativePdf.SaveAnnotations(this,mode=="pdf-embed");
            if(mode=="pdf-navigate")return PdfNavigation.Run(this);
            file=Program.LocalPath(file);root=Program.LocalPath(root);Program.CheckPath(root,file);
            if(main!=null){main=Program.LocalPath(main);Program.CheckPath(root,main);}
            if(dirtyFiles!=null)dirtyFiles=dirtyFiles.Select(Program.LocalPath).ToArray();
            Program.Check(Regex.IsMatch(Extension,@"^\.(typ|tex|md|markdown|qmd|mdx|mdwn|mdc)$"),"Open a Typst, Markdown, TeX or Quarto document.");
            if(mode=="external")return Documents.External(this);
            if(mode=="notes"||mode=="links")return Notes.ShowFor(this,mode);
            if(mode=="review"||mode=="spell")return Review.Start(this,mode);
            if(mode=="export")return Documents.Export(this);
            if(mode=="cite"||mode=="reference"||mode=="uncited")return Library.Run(this,mode);
            Program.Check(Extension==".typ","Open a Typst file first.");
            if(mode=="research")return ResearchForm.Run(this);
            if(mode=="chemistry")return Molecule.Run(this);
            if(mode=="doi-only"||mode=="doi-cite")return Library.PasteDoi(this,mode=="doi-only",Library.FetchDoi);
            if(mode=="present"){Documents.Present(this);return null;}
            if(mode=="fix"||mode=="math")return Corrections.Run(this,mode);
            if(mode=="arrange")return NativePdf.FigureBounds(this);
            if(mode=="grid")return GridEdit.Run(this);
            throw new InvalidDataException("Unknown action");
        }
        internal static int Run(string mode){
            try{
                Application.EnableVisualStyles();Application.SetCompatibleTextRenderingDefault(false);
                string input;using(var r=new StreamReader(Console.OpenStandardInput(),Program.Utf8))input=r.ReadToEnd();
                Program.Check(!String.IsNullOrWhiteSpace(input),"No request was received from the editor.");
                var w=Json.Deserialize<Writing>(input)??new Writing();
                string result=w.Execute(mode);
                if(result!=null)using(var output=new StreamWriter(Console.OpenStandardOutput(),Program.Utf8))output.Write(result);
            }catch(Exception e){
                using(var output=new StreamWriter(Console.OpenStandardOutput(),Program.Utf8))
                    output.Write(Json.Serialize(new{error=e.GetBaseException().Message}));
            }
            return 0;
        }
    }
}
