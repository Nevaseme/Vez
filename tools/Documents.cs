// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Text.RegularExpressions;
using System.Windows.Forms;

namespace TypstTools {
    internal static class Documents {
        internal static string Template(string kind){
            string[] sections;
            switch(kind){
                case "実験レポート":sections=new[]{"目的","原理","実験方法","結果","考察","結論"};break;
                case "卒業論文":sections=new[]{"要旨","序論","研究手法","結果","考察","結論","謝辞"};break;
                case "Lab report":sections=new[]{"Objective","Theory","Method","Results","Discussion","Conclusion"};break;
                case "Thesis":sections=new[]{"Abstract","Introduction","Methods","Results","Discussion","Conclusion","Acknowledgements"};break;
                case "Slides":return "#set page(paper: \"presentation-16-9\", margin: 1cm)\n#set text(size: 26pt)\n= Title\n\n#pagebreak()\n= Results\n";
                case "Blank":return "";
                default:sections=new[]{"Introduction","Results","Conclusion"};break;
            }
            bool ja=kind=="実験レポート"||kind=="卒業論文";
            return "#set page(paper: \"a4\", numbering: \"1\")\n#set text("+(ja?"lang: \"ja\", font: (\"Yu Mincho\", \"MS Mincho\"), ":"")+"size: 11pt)\n#set heading(numbering: \"1.1\")\n"+
                "#align(center)[#text(size: 18pt, weight: \"bold\","+Program.Literal(kind)+")]\n\n"+
                (sections.Length>6?"#outline()\n#pagebreak()\n":"")+"= "+String.Join("\n\n= ",sections)+"\n\n// #bibliography(\"refs.bib\")\n";
        }
        internal static string New(){
            var k=Writing.Pick("New document",new[]{"Blank","実験レポート","卒業論文","Lab report","Report","Thesis","Slides","From a .typ file…"});
            if(k==null)return null;
            string source=Template(k);
            if(k.StartsWith("From"))using(var pick=new OpenFileDialog{Filter="Typst|*.typ"}){
                if(pick.ShowDialog()!=DialogResult.OK)return null;
                source=Writing.Read(Program.LocalPath(pick.FileName));
            }
            using(var pick=new SaveFileDialog{Filter="Typst|*.typ",FileName="main.typ",Title="Create new document"}){
                if(pick.ShowDialog()!=DialogResult.OK)return null;
                string path=Program.LocalPath(pick.FileName),dir=Path.GetDirectoryName(path);
                Program.Check(!File.Exists(path)&&Path.GetExtension(path).Equals(".typ",StringComparison.OrdinalIgnoreCase),"Choose a new .typ filename.");
                Writing.Create(path,source);
                if(k!="Blank"&&k!="Slides"&&!k.StartsWith("From")){
                    string refs=Path.Combine(dir,"refs.bib");
                    if(!File.Exists(refs))Writing.Create(refs,"");
                    Directory.CreateDirectory(Path.Combine(dir,"images"));
                }
                return Writing.Open(path);
            }
        }
        static void Saved(Writing w){
            Program.Check(!w.dirty&&(w.dirtyFiles==null||w.dirtyFiles.Length==0),"Save your open project files before exporting or presenting.");
        }
        internal static void Present(Writing w){
            Saved(w);
            string file=Manuscript.Compile(w.main??w.file,w.root,false,false);
            using(var view=new Reader(file,true))view.ShowDialog();
        }
        internal static void Compile(string exe,string args,string dir){
            using(var child=new Process{StartInfo=new ProcessStartInfo(exe,args){
                WorkingDirectory=dir,UseShellExecute=false,CreateNoWindow=true,RedirectStandardError=true,
                RedirectStandardOutput=true,RedirectStandardInput=true}}){
                string first="";
                child.ErrorDataReceived+=(s,e)=>{if(e.Data!=null&&first.Length<700)first+=e.Data+"\n";};
                child.OutputDataReceived+=(s,e)=>{};
                child.Start();child.StandardInput.Close();child.BeginOutputReadLine();child.BeginErrorReadLine();
                if(!child.WaitForExit(120000)){child.Kill();throw new TimeoutException("Compilation took over two minutes.");}
                child.WaitForExit();
                Program.Check(child.ExitCode==0,"Compilation failed.\n"+first);
            }
        }
        internal static void Pages(string file,string root,string dest,string type){
            Program.Check(type=="png"||type=="svg","Unsupported export type.");
            Program.Check(!Directory.Exists(dest)&&!File.Exists(dest),"Choose a new output folder.");
            var tinymist=Path.GetFullPath(Path.Combine(AppDomain.CurrentDomain.BaseDirectory,@"..\runtime\tinymist.exe"));
            string stage=dest+".tmp-"+Guid.NewGuid().ToString("N");
            Directory.CreateDirectory(stage);
            try{
                Compile(tinymist,"compile"+Compilation.Arguments(root)+" --root "+Program.QuoteArg(root)+" "+Program.QuoteArg(file)+" "+
                    Program.QuoteArg(Path.Combine(stage,"page-{0p}."+type)),root);
                Program.Check(Directory.GetFiles(stage,"*."+type).Length>0,"No pages produced.");
                Directory.Move(stage,dest);
            }finally{
                if(Directory.Exists(stage)){
                    foreach(string f in Directory.GetFiles(stage,"page-*."+type))File.Delete(f);
                    Directory.Delete(stage);
                }
            }
        }
        static readonly string[] Allowed={".typ",".bib",".yaml",".yml",".csv",".tsv",".toml",".png",".jpg",".jpeg",".webp",".gif",".svg",".pdf",".md",".tex",".qmd",".csl",".json"};
        internal static void Archive(string path,string root,IEnumerable<string> files){
            var all=files.ToList();
            Program.Check(all.Count>0&&all.Count<5000&&Path.GetExtension(path).Equals(".zip",StringComparison.OrdinalIgnoreCase),"Choose files and a new ZIP name.");
            long length=0;
            string part=path+"."+Guid.NewGuid().ToString("N")+".tmp";
            try{
                using(var z=new ZipArchive(new FileStream(part,FileMode.CreateNew,FileAccess.Write),ZipArchiveMode.Create)){
                    foreach(var file in all){
                        string name=Path.GetFullPath(file);Program.CheckPath(root,name);
                        Program.Check(Allowed.Contains(Path.GetExtension(name).ToLowerInvariant()),"Unexpected archive entry.");
                        var relative=name.Substring(Program.Prefix(root).Length).Replace('\\','/');
                        Program.Check(!relative.Split('/').Any(s=>s.StartsWith("."))&&!relative.EndsWith(".vez-review.json"),"Excluded private file.");
                        using(var input=File.OpenRead(name)){
                            length+=input.Length;Program.Check(length<=512L*1024*1024,"Archive input exceeds 512 MiB.");
                            using(var output=z.CreateEntry(relative,CompressionLevel.Fastest).Open())input.CopyTo(output);
                        }
                    }
                }
                File.Move(part,path);
            }finally{if(File.Exists(part))File.Delete(part);}
        }
        sealed class FileList:ToolForm {
            readonly CheckedListBox list=new CheckedListBox{Dock=DockStyle.Fill,CheckOnClick=true,HorizontalScrollbar=true};
            public FileList(Writing w):base("Files to include in ZIP"){
                foreach(var f in w.Files(@"\.[a-z0-9]+$").Where(p=>Allowed.Contains(Path.GetExtension(p).ToLowerInvariant())&&!p.EndsWith(".vez-review.json"))){
                    var rel=f.Substring(Program.Prefix(w.root).Length);
                    list.Items.Add(rel,f==(w.main??w.file));
                }
                Body.Controls.Add(list);Status.Text="Review the selected files before sharing the archive.";
                Add(TopBar,"Select all",()=>{for(int i=0;i<list.Items.Count;i++)list.SetItemChecked(i,true);});
                Add(Footer,"Save ZIP…",()=>{
                    using(var d=new SaveFileDialog{Filter="Archive|*.zip",FileName="submission.zip",InitialDirectory=w.Dir}){
                        if(d.ShowDialog()!=DialogResult.OK)return;
                        Archive(Program.LocalPath(d.FileName),w.root,list.CheckedItems.Cast<string>().Select(x=>Path.Combine(w.root,x)));
                        Done("");
                    }
                },true);
            }
        }
        internal static string Export(Writing w){
            Saved(w);
            var kind=Writing.Pick("Export saved document",new[]{"PNG pages","SVG pages","ZIP with selected project files"});
            if(kind==null)return null;
            if(kind.StartsWith("ZIP")){using(var dlg=new FileList(w))dlg.ShowDialog();return null;}
            Program.Check(w.Extension==".typ","Open a Typst document to export images.");
            using(var dir=new FolderBrowserDialog{Description="Select parent folder for exported pages",SelectedPath=w.Dir}){
                if(dir.ShowDialog()!=DialogResult.OK)return null;
                string ext=kind.Substring(0,3).ToLowerInvariant();
                string target=Path.Combine(Program.LocalPath(dir.SelectedPath),Path.GetFileNameWithoutExtension(w.main??w.file)+"-"+ext+"-"+DateTime.Now.ToString("yyyyMMdd-HHmmss"));
                Pages(w.main??w.file,w.root,target,ext);Writing.Info("Saved pages in "+target);
            }
            return null;
        }
        static string Compiler(string[] names){
            foreach(string exe in names)
                foreach(var dir in (Environment.GetEnvironmentVariable("PATH")??"").Split(';')){
                    string path=dir.Trim().Trim('"');
                    if(!Regex.IsMatch(path,@"^[A-Za-z]:\\"))continue;
                    string full=Path.Combine(path,exe);
                    if(File.Exists(full))return full;
                }
            using(var pick=new OpenFileDialog{Filter="Compiler|"+String.Join(";",names),Title="Locate "+String.Join(" / ",names)}){
                if(pick.ShowDialog()!=DialogResult.OK)return null;
                Program.Check(names.Contains(Path.GetFileName(pick.FileName),StringComparer.OrdinalIgnoreCase),"Invalid compiler name.");
                return Program.LocalPath(pick.FileName);
            }
        }
        internal static string External(Writing w){
            Saved(w);bool quarto=w.Extension==".qmd";
            Program.Check(quarto||w.Extension==".tex","Open a .qmd or .tex file.");
            string exe=Compiler(quarto?new[]{"quarto.exe"}:new[]{"lualatex.exe","xelatex.exe","pdflatex.exe"});
            if(exe==null||!Writing.Confirm("Run "+exe+"\n\n"+w.file+"\n\nOnly render trusted documents. Quarto may execute code and project hooks."))return null;
            string preview="vez-"+Guid.NewGuid().ToString("N");
            string dir=quarto?w.Dir:Path.Combine(Program.Cache,preview);
            Directory.CreateDirectory(dir);
            string file=Path.Combine(dir,preview+".pdf");
            string args=quarto?"render "+Program.QuoteArg(w.file)+" --to pdf --output "+preview+".pdf":
                "-no-shell-escape -interaction=nonstopmode -halt-on-error -output-directory="+Program.QuoteArg(dir)+" -jobname="+preview+" "+Program.QuoteArg(w.file);
            try{
                Action build=()=>Compile(exe,args,w.Dir);
                build();Program.Check(File.Exists(file),"No PDF in the document directory. Check project output settings.");
                using(var reader=new Reader(file,false,build,w.file))reader.ShowDialog();
            }finally{
                if(File.Exists(file))File.Delete(file);
                if(!quarto){
                    foreach(string f in Directory.GetFiles(dir,preview+".*"))File.Delete(f);
                    if(!Directory.EnumerateFileSystemEntries(dir).Any())Directory.Delete(dir);
                }
            }
            return null;
        }
    }
}
