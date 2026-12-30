// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Text;
using System.Text.RegularExpressions;
using System.Windows.Forms;

namespace TypstTools {
    internal static class Tinymist {
        static object Get(object row,string key){
            var obj=row as IDictionary<string,object>;object value;
            return obj!=null&&obj.TryGetValue(key,out value)?value:null;
        }
        static string Str(object row,string key){return Convert.ToString(Get(row,key),CultureInfo.InvariantCulture)??"";}
        internal static string AddFonts(){
            using(var d=new FolderBrowserDialog{Description="Additional Typst fonts"}){
                return d.ShowDialog()==DialogResult.OK?Writing.Json.Serialize(new{directory=Program.LocalPath(d.SelectedPath)}):null;
            }
        }
        internal static string Format(){
            string format=Writing.Pick("Export with Tinymist",new[]{"PDF","PNG","SVG","Text","HTML","Markdown","LaTeX","Query"});
            if(format==null)return null;
            var options=new Dictionary<string,object>();
            if(format=="Query"){
                string selector=Writing.Ask("Typst selector","heading");
                if(String.IsNullOrEmpty(selector))return null;
                options["selector"]=selector;options["format"]="json";options["pretty"]=true;
            }
            if(format=="PNG"){
                int ppi;string requested=Writing.Ask("Pixels per inch","144");
                if(requested==null)return null;
                Program.Check(Int32.TryParse(requested,out ppi)&&ppi>=24&&ppi<=1200,"Use 24–1200 ppi.");
                options["ppi"]=ppi;
            }
            return Writing.Json.Serialize(new{format,options});
        }
        internal static string Run(Writing w,string mode){
            var rows=w.rows??new object[0];
            switch(mode){
                case "tm-activity":Show("Tinymist · Requests",w.report as string);break;
                case "tm-ast":Show("Typst syntax",w.report as string);break;
                case "tm-server":{
                    var primary=Get(w.report,"primary");var stats=Get(primary,"stats");
                    string alloc=Regex.Replace(Str(stats,"alloc"),@"<style[\s\S]*?</style>","",RegexOptions.IgnoreCase);
                    alloc=Regex.Replace(alloc,@"</tr>","\r\n");alloc=Regex.Replace(alloc,"</td>","\t");
                    alloc=WebUtility.HtmlDecode(Regex.Replace(alloc,"<[^>]+>",""));
                    Show("Tinymist · Server",Str(primary,"root")+"\r\n"+Writing.Json.Serialize(Get(primary,"fontPaths"))+"\r\n"+alloc.Trim());break;
                }
                case "tm-summary":
                    Show(w.japanese?"原稿の統計":"Document summary",Summary(w),
                        w.japanese?"Ctrl+A で全文を選択し、Ctrl+C でコピーできます。":"Press Ctrl+A to select the entire report, then Ctrl+C to copy it.");
                    break;
                case "tm-profile":case "tm-test":case "tm-cov":Show("Tinymist",Profile(w,mode));break;
                case "tm-font":
                    using(var fonts=new Fonts(w))return fonts.ShowDialog()==DialogResult.OK?fonts.Result:null;
                case "tm-symbol":{
                    var lookup=rows.Where(r=>Str(r,"id").StartsWith("sym.",StringComparison.Ordinal))
                        .GroupBy(r=>Str(r,"value")+"    "+Str(r,"id")+"   ·   "+Str(r,"category")).ToDictionary(g=>g.Key,g=>g.First());
                    var s=Writing.Pick("Insert symbol",lookup.Keys);
                    if(s==null)return null;
                    var selected=lookup[s];
                    string type=Writing.Pick("Insert as",new[]{Str(selected,"value"),"#"+Str(selected,"id"),Str(selected,"id").Substring(4)});
                    return type==null?null:w.Insert(type);
                }
                case "tm-label":{
                    string label=Writing.Pick("Document labels",rows.Select(o=>Str(o,"name").Trim('<','>')).Where(n=>n.Length>0).Distinct());
                    return label==null?null:w.Insert((w.start>0&&w.text[w.start-1]=='@'?"":"@")+label);
                }
                case "tm-create-package":case "tm-package":return Package(w,mode=="tm-create-package");
                case "tm-gallery":return Gallery(w);
                case "tm-insert":{
                    string dir=Program.LocalPath(w.packageDir),file=Program.LocalPath(w.output);
                    Program.Check(Program.Inside(dir,file)&&file.EndsWith(".typ",StringComparison.OrdinalIgnoreCase),"Invalid entry.");
                    string body=Writing.Read(file,1048576);
                    string[] extra=Directory.EnumerateFileSystemEntries(dir).Where(p=>!String.Equals(p,file,StringComparison.OrdinalIgnoreCase)).Take(10).Select(p=>Path.GetFileName(p)).ToArray();
                    if(extra.Length!=0&&!Writing.Confirm("Insert only the template source? Check relative paths to these files before compiling.\n"+String.Join("\n",extra)+"\n"+dir))return null;
                    return w.Insert(body);
                }
                case "tm-export":return SaveOutputs(w);
                case "tm-snapshot":return Snapshot(w);
            }
            return null;
        }
        internal static string AfterExport(string ext,string target,bool multiple){
            if(ext!="pdf"&&ext!="png"&&ext!="svg")return null;
            string action=Environment.GetEnvironmentVariable("VEZ_AFTER_"+ext.ToUpperInvariant());
            if((String.IsNullOrEmpty(action)||action=="ask")&&ext=="pdf"&&!multiple)
                action=Writing.Confirm("Open the exported PDF in Vez?")?"vez":"save";
            if(action=="system"||multiple&&action=="vez"){
                Process.Start(new ProcessStartInfo(target){UseShellExecute=true});return null;
            }
            if(action!="vez")return null;
            return ext=="pdf"?Writing.Json.Serialize(new{pdf=target}):Writing.Open(target);
        }
        internal static string SaveOutputs(Writing w){
            var rows=w.rows??new object[0];
            Program.Check(rows.Length>0&&rows.Length<=4096,"Tinymist returned no pages.");
            var extensions=new Dictionary<string,string>{
                {"Pdf","pdf"},{"Text","txt"},{"Markdown","md"},{"TeX","tex"},{"Html","html"},
                {"Png","png"},{"Svg","svg"},{"Query","json"},{"Bundle","zip"}
            };
            string ext=extensions[w.output.Substring("tinymist.export".Length)];
            var stem=Path.GetFileNameWithoutExtension(w.main??w.file);
            if(rows.Length==1){
                string target;
                using(var d=new SaveFileDialog{FileName=stem+"."+ext,Filter=ext.ToUpperInvariant()+"|*."+ext,InitialDirectory=w.Dir,RestoreDirectory=true,OverwritePrompt=true}){
                    if(d.ShowDialog()!=DialogResult.OK)return null;
                    target=Program.LocalPath(d.FileName);
                }
                Program.Check(Path.GetExtension(target).Equals("."+ext,StringComparison.OrdinalIgnoreCase),"Choose a ."+ext+" filename.");
                string part=target+"."+Guid.NewGuid().ToString("N")+".tmp";
                try{
                    WriteBytes(rows[0],part);
                    if(File.Exists(target))File.Replace(part,target,null);else File.Move(part,target);
                }finally{if(File.Exists(part))File.Delete(part);}
                return AfterExport(ext,target,false);
            }
            using(var folder=new FolderBrowserDialog{Description="Choose a folder for "+rows.Length+" pages",SelectedPath=w.Dir}){
                if(folder.ShowDialog()!=DialogResult.OK)return null;
                string dir=Program.LocalPath(folder.SelectedPath);
                string dest=Path.Combine(dir,stem+"-"+ext);
                Program.Check(!Directory.Exists(dest)&&!File.Exists(dest),"An export folder already exists. Choose another folder.");
                string stage=dest+"."+Guid.NewGuid().ToString("N")+".tmp";
                Directory.CreateDirectory(stage);
                try{
                    int page=0;
                    foreach(var row in rows)WriteBytes(row,Path.Combine(stage,(++page).ToString("D4")+"."+ext));
                    Directory.Move(stage,dest);
                }finally{
                    if(Directory.Exists(stage)){
                        foreach(string f in Directory.EnumerateFiles(stage,"*."+ext))File.Delete(f);
                        Directory.Delete(stage);
                    }
                }
                return AfterExport(ext,dest,true);
            }
        }
        internal static string Snapshot(Writing w){
            Program.Check(w.rows!=null&&w.rows.Length==1,"No compiled PDF.");
            string dir=Directory.CreateDirectory(Path.Combine(Program.Cache,"view")).FullName;
            string bytes=Str(w.rows[0],"data");
            Program.Check(bytes.StartsWith("JVBERi0",StringComparison.Ordinal),"The current PDF is unavailable.");
            byte[] decoded=Convert.FromBase64String(bytes);
            string name;
            using(var hash=System.Security.Cryptography.SHA256.Create())
                name=BitConverter.ToString(hash.ComputeHash(decoded)).Replace("-","")+".pdf";
            string target=Path.Combine(dir,name);
            if(!File.Exists(target)){
                string tmp=target+"."+Guid.NewGuid().ToString("N")+".tmp";
                try{
                    using(var stream=new FileStream(tmp,FileMode.CreateNew))stream.Write(decoded,0,decoded.Length);
                    try{File.Move(tmp,target);}catch(IOException){if(!File.Exists(target))throw;}
                }finally{if(File.Exists(tmp))File.Delete(tmp);}
            }
            foreach(var old in new DirectoryInfo(dir).EnumerateFiles("*.pdf").Where(f=>f.Name!=name&&Regex.IsMatch(f.Name,@"^[a-fA-F0-9]{64}\.pdf$")&&f.LastWriteTimeUtc<DateTime.UtcNow.AddDays(-7)).Take(12)){
                try{old.Delete();}catch(IOException){}catch(UnauthorizedAccessException){}
            }
            return Writing.Json.Serialize(new{pdf=target});
        }
        static void WriteBytes(object row,string path){
            var raw=Str(row,"data");
            Program.Check(raw.Length>0,"Tinymist did not return export data.");
            var bytes=Convert.FromBase64String(raw);
            using(var stream=new FileStream(path,FileMode.CreateNew))stream.Write(bytes,0,bytes.Length);
        }
        static string Counts(string text,bool ja){
            int chars=new StringInfo(text).LengthInTextElements;
            int words=NativePdf.WordCount(text);
            if(ja)return chars.ToString("N0")+" 文字、約 "+words.ToString("N0")+" 語";
            return chars.ToString("N0")+(chars==1?" character":" characters")+
                " · about "+words.ToString("N0")+(words==1?" word":" words");
        }
        internal static string Summary(Writing w){
            bool ja=w.japanese;
            var report=new StringBuilder();
            var source=Path.GetFileName(w.file);
            var main=Path.GetFileName(String.IsNullOrEmpty(w.main)?w.file:w.main);
            report.AppendLine((ja?"組版後の文書全体":"Typeset document")+(String.IsNullOrEmpty(main)?"":"   "+main));
            if(w.page>0)report.AppendLine(w.page+(ja?" ページ":w.page==1?" page":" pages"));
            if(w.encoded!=null){
                string text=Program.Utf8.GetString(Convert.FromBase64String(w.encoded));
                report.AppendLine((ja?"文書全体　":"Document text   ")+Counts(text,ja));
                report.AppendLine(ja?"組版後のテキストを、空白と改行を含めて数えています。":
                    "Counts include spaces and line breaks in the typeset text.");
            }
            if(w.end>w.start){
                string selected=w.text.Substring(w.start,w.end-w.start);
                report.AppendLine((ja?"原稿の選択範囲（Typst の記法を含む）　":"Selected source (including Typst markup)   ")+Counts(selected,ja));
            }
            if(w.encoded!=null||w.end>w.start)report.AppendLine(ja?"語数は概算です。日本語の文章では文字数を目安にしてください。":
                "Word counts are estimates. For languages without spaces between words, use the character count.");
            if(w.diagnostics!=null&&w.diagnostics.Length==2){
                report.AppendLine().AppendLine((ja?"編集中のファイル":"Active file")+(String.IsNullOrEmpty(source)?"":"   "+source));
                report.AppendLine(ja?"エラー "+w.diagnostics[0]+" 件、警告 "+w.diagnostics[1]+" 件":
                    "Errors   "+w.diagnostics[0]+"     Warnings   "+w.diagnostics[1]);
            }
            if(w.elapsed.HasValue)report.AppendLine().AppendLine((ja?
                "直近の組版時間（開始通知から終了通知まで）　":
                "Last compilation (measured between notifications)   ")+w.elapsed+" ms");
            var used=w.used??new object[0];
            report.AppendLine().AppendLine(ja?"使用フォント":"Fonts used in the document");
            if(used.Length==0)report.AppendLine(ja?"フォントの情報を取得できませんでした。":"No font information was available.");
            foreach(var font in used){
                string name=Str(font,"fullName"),style=Str(font,"style"),weight=Str(font,"weight");
                if(name.Length==0)name=Str(font,"family");
                if(name.Length==0)continue;
                report.Append("• ").Append(name);
                if(style.Length>0&&style!="normal")report.Append("  ").Append(style);
                if(weight.Length>0)report.Append(ja?"　太さ ":"  ·  weight ").Append(weight);
                string uses=Str(font,"uses");
                if(uses.Length>0)report.Append(ja?"　使用回数 ":"  ·  uses ").Append(uses);
                var file=Path.GetFileName(Str(font,"firstOccurFile"));
                int line;
                if(!String.IsNullOrEmpty(file)){
                    report.Append(ja?"　最初に使った箇所 ":"  ·  first used in ").Append(file);
                    if(int.TryParse(Str(font,"firstOccurLine"),out line)&&line>0)
                        report.Append(ja?" の "+line+" 行目":", line "+line);
                }
                report.AppendLine();
            }
            var found=new HashSet<string>((w.families??new object[0]).Select(x=>Str(x,"name")),StringComparer.OrdinalIgnoreCase);
            if(w.checkFonts!=false&&found.Count>0){
                var missing=new SortedSet<string>(StringComparer.OrdinalIgnoreCase);
                foreach(Match match in Regex.Matches(w.text,"\\bfont\\s*:\\s*(?:\\([^)]*\\)|\"[^\"]+\")")){
                    foreach(Match name in Regex.Matches(match.Value,"\"([^\"]+)\"")){
                        if(!found.Contains(name.Groups[1].Value))missing.Add(name.Groups[1].Value);
                    }
                }
                if(missing.Count>0)report.AppendLine().AppendLine(ja?"編集中のファイルで指定したフォントのうち、Tinymist が見つけられなかったもの":"Font names in the active file not found by Tinymist").AppendLine(String.Join(", ",missing));
            }
            return report.ToString();
        }
        sealed class Fonts:ToolForm{
            Font sample;
            internal Fonts(Writing w):base("Typst fonts"){
                var used=new HashSet<string>((w.used??new object[0]).Select(f=>Str(f,"family")),StringComparer.OrdinalIgnoreCase);
                var names=(w.families??new object[0]).Select(f=>Str(f,"name")).Where(n=>n.Length>0).OrderBy(n=>n).ToArray();
                var list=new ListBox{Dock=DockStyle.Fill,IntegralHeight=false};
                var example=new TextBox{Dock=DockStyle.Bottom,Height=102,Multiline=true,Text="Aa Bb Cc  0123  αβγ  ∑∫  日本語"};
                var search=new TextBox{Width=290};
                var filter=new CheckBox{Text="Used in document",AutoSize=true};
                TopBar.Controls.Add(search);TopBar.Controls.Add(filter);
                Body.Controls.Add(list);Body.Controls.Add(example);
                Action update=()=>{
                    list.BeginUpdate();list.Items.Clear();
                    foreach(string n in names)if((!filter.Checked||used.Contains(n))&&n.IndexOf(search.Text,StringComparison.OrdinalIgnoreCase)>=0)list.Items.Add(n);
                    if(list.Items.Count>0)list.SelectedIndex=0;list.EndUpdate();
                };
                list.SelectedIndexChanged+=(s,e)=>{
                    string name=list.SelectedItem as string;if(name==null)return;
                    Font next;
                    try{next=new Font(name,24);}catch{next=new Font(Font.FontFamily,24);}
                    example.Font=next;if(sample!=null)sample.Dispose();sample=next;
                    Status.Text=next.Name.Equals(name,StringComparison.OrdinalIgnoreCase)?name:"Windows preview fallback   "+next.Name;
                };
                filter.CheckedChanged+=(s,e)=>update();search.TextChanged+=(s,e)=>update();update();
                Action accept=()=>{if(list.SelectedItem!=null)Done(w.Insert(Writing.Json.Serialize(list.SelectedItem)));};
                AcceptButton=Add(Footer,"Insert font name",accept,true);list.DoubleClick+=(s,e)=>accept();
            }
            protected override void Dispose(bool disposing){if(disposing&&sample!=null)sample.Dispose();base.Dispose(disposing);}
        }
        internal class ReportBox:TextBox {
            protected override bool ProcessCmdKey(ref Message message,Keys key){
                if(key!=(Keys.Control|Keys.A))return base.ProcessCmdKey(ref message,key);
                SelectAll();
                return true;
            }
        }
        static void Show(string title,string text,string shortcut=null){
            bool wrap=shortcut!=null;
            using(var form=new Form{Text=title+" — Vez",StartPosition=FormStartPosition.CenterScreen,ClientSize=new Size(760,490),AutoScaleMode=AutoScaleMode.Dpi}){
                var body=new ReportBox{Dock=DockStyle.Fill,AccessibleName=title,ReadOnly=true,Multiline=true,ScrollBars=wrap?ScrollBars.Vertical:ScrollBars.Both,WordWrap=wrap,
                    Font=wrap?new Font(SystemFonts.MessageBoxFont.FontFamily,10):new Font("Consolas",10),Text=(text??"").Replace("\r\n","\n").Replace("\n","\r\n")};
                form.Controls.Add(body);
                if(wrap)form.Controls.Add(new Label{Dock=DockStyle.Bottom,AutoSize=true,Padding=new Padding(5),Text=shortcut});
                form.Shown+=(s,e)=>{body.Focus();body.Select(0,0);};
                form.ShowDialog();
            }
        }
        static string Package(Writing w,bool create){
            var root=Path.Combine(Program.LocalPath(w.packageDir),"local");
            if(create){
                string name=Writing.Ask("Local package name","");if(name==null)return null;
                Program.Check(Regex.IsMatch(name,@"^[a-z][a-z0-9-]{0,59}$"),"Use a lowercase package name.");
                string dir=Path.Combine(root,name,"0.1.0");
                Program.Check(!Directory.Exists(dir),"Package already exists.");Directory.CreateDirectory(dir);
                Writing.Create(Path.Combine(dir,"typst.toml"),"[package]\nname = \""+name+"\"\nversion = \"0.1.0\"\nentrypoint = \"lib.typ\"\n");
                var library=Path.Combine(dir,"lib.typ");Writing.Create(library,"#let example = [Hello]\n");return Writing.Open(library);
            }
            Program.Check(Directory.Exists(root),"No local Typst packages.");
            var all=new Dictionary<string,string>();
            foreach(var package in Directory.EnumerateDirectories(root)){
                if((File.GetAttributes(package)&FileAttributes.ReparsePoint)!=0)continue;
                foreach(var ver in Directory.EnumerateDirectories(package)){
                    if((File.GetAttributes(ver)&FileAttributes.ReparsePoint)!=0)continue;
                    string meta=Path.Combine(ver,"typst.toml");if(!File.Exists(meta))continue;
                    var entry=Regex.Match(Writing.Read(meta,262144),"(?m)^\\s*entrypoint\\s*=\\s*['\"]([^'\"]+)['\"]");
                    if(!entry.Success)continue;
                    var file=Path.GetFullPath(Path.Combine(ver,entry.Groups[1].Value));
                    if(Program.Inside(ver,file)&&file.EndsWith(".typ",StringComparison.OrdinalIgnoreCase)&&File.Exists(file))
                        all["@local/"+Path.GetFileName(package)+":"+Path.GetFileName(ver)]=file;
                }
            }
            string choice=Writing.Pick("Open local package",all.Keys);return choice==null?null:Writing.Open(all[choice]);
        }
        static string Gallery(Writing w){
            string mode=Writing.Pick("Typst templates",new[]{"Browse Typst Universe","Enter a package name"});
            if(mode==null)return null;
            string spec;
            if(mode.StartsWith("Browse")){
                using(var http=new HttpClient{Timeout=TimeSpan.FromSeconds(20),MaxResponseContentBufferSize=16777216}){
                    var index=Writing.Json.Deserialize<object[]>(http.GetStringAsync("https://packages.typst.org/preview/index.json").GetAwaiter().GetResult());
                    var entries=index.Where(item=>Get(item,"template")!=null)
                        .GroupBy(item=>Str(item,"name")).Select(g=>g.Last()).ToDictionary(
                            item=>Str(item,"name")+"   "+Str(item,"description"),item=>"@preview/"+Str(item,"name")+":"+Str(item,"version"));
                    string picked=Writing.Pick("Typst Universe",entries.Keys);if(picked==null)return null;
                    spec=entries[picked];
                }
            }else spec=Writing.Ask("Typst package","@preview/");
            if(String.IsNullOrEmpty(spec))return null;
            Program.Check(Regex.IsMatch(spec,@"^@(local|preview)/[A-Za-z0-9_-]+(:[0-9]+\.[0-9]+\.[0-9]+)?$"),"Invalid package.");
            if(w.output=="tm-insert"){
                string dir=Path.Combine(Program.Cache,"templates",Guid.NewGuid().ToString("N"));
                Directory.CreateDirectory(dir);
                return Writing.Json.Serialize(new{spec,directory=dir});
            }
            using(var folder=new FolderBrowserDialog{Description="Choose an empty folder for "+spec,SelectedPath=w.root}){
                if(folder.ShowDialog()!=DialogResult.OK)return null;
                string dir=Program.LocalPath(folder.SelectedPath);
                Program.Check(!Directory.EnumerateFileSystemEntries(dir).Any(),"Select an empty folder.");
                return Writing.Json.Serialize(new{spec,directory=dir});
            }
        }

        // trace-lsp sends a stream of framed JSON messages. Timing records
        // are paired on each worker thread; inclusive times can overlap.
        internal static string Timings(string stream){
            foreach(var packet in Regex.Split(stream,@"Content-Length: \d+\r?\n\r?\n")){
                if(String.IsNullOrWhiteSpace(packet))continue;
                var msg=Writing.Json.DeserializeObject(packet);
                var trace=Str(Get(msg,"result"),"tracingData");
                if(trace.Length==0)continue;
                var frames=new Dictionary<string,Stack<KeyValuePair<string,double>>>();
                var times=new Dictionary<string,double>();
                var counts=new Dictionary<string,int>();
                foreach(var ev in Writing.Json.Deserialize<object[]>(trace)){
                    var key=Str(ev,"pid")+"."+Str(ev,"tid");
                    if(!frames.ContainsKey(key))frames[key]=new Stack<KeyValuePair<string,double>>();
                    var stack=frames[key];double t=Convert.ToDouble(Get(ev,"ts"),CultureInfo.InvariantCulture);
                    string ph=Str(ev,"ph"),name=Str(ev,"name");double elapsed;
                    if(ph=="B"){stack.Push(new KeyValuePair<string,double>(name,t));continue;}
                    if(ph=="E"&&stack.Count>0){var top=stack.Pop();name=top.Key;elapsed=t-top.Value;}
                    else if(ph=="X")elapsed=Convert.ToDouble(Get(ev,"dur"),CultureInfo.InvariantCulture);
                    else continue;
                    if(!times.ContainsKey(name)){times[name]=0;counts[name]=0;}
                    times[name]+=elapsed;counts[name]++;
                }
                return "Inclusive time (ms)    Calls    Operation\r\n"+String.Join("\r\n",times.OrderByDescending(k=>k.Value)
                    .Select(k=>String.Format(CultureInfo.InvariantCulture,"{0,19:0.000} {1,8}    {2}",k.Value/1000,counts[k.Key],k.Key)));
            }
            throw new InvalidDataException("No timing data returned.");
        }
        internal static string Profile(Writing w,string mode){
            string exe=Path.GetFullPath(Path.Combine(AppDomain.CurrentDomain.BaseDirectory,@"..\runtime\tinymist.exe"));
            bool testing=mode=="tm-test",trace=mode=="tm-profile";
            var file=w.main??w.file;
            Program.Check(!w.dirty&&!w.IsDirty(file),"Save the document first.");
            string dir=Path.Combine(Path.GetTempPath(),"vez-"+Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(dir);
            var cov=Path.Combine(dir,@"target\coverage.json");
            try{
                string verb=trace?"trace-lsp":testing?"test --coverage --print-coverage full":"cov";
                var info=new ProcessStartInfo(exe,verb+(trace?Compilation.Arguments(w.root):"")+" --root "+Program.QuoteArg(w.root)+" "+Program.QuoteArg(file)){
                    WorkingDirectory=dir,UseShellExecute=false,CreateNoWindow=true,RedirectStandardInput=true,
                    RedirectStandardOutput=true,RedirectStandardError=true,StandardOutputEncoding=Encoding.UTF8,StandardErrorEncoding=Encoding.UTF8};
                var duration=Stopwatch.StartNew();
                using(var p=Process.Start(info)){
                    p.StandardInput.Close();
                    var stdout=p.StandardOutput.ReadToEndAsync();var stderr=p.StandardError.ReadToEndAsync();
                    if(!p.WaitForExit(90000)){p.Kill();throw new TimeoutException("Tinymist timed out.");}
                    string output=stdout.Result;
                    string log=Regex.Replace(stderr.Result,@"\x1B\[[0-9;]*m","");
                    if(p.ExitCode!=0)return log+"\r\n"+output;
                    if(trace){
                        string total="End-to-end compile including startup   "+duration.ElapsedMilliseconds+" ms\r\n";
                        if(output.Contains("tracingData")){
                            try{return total+Timings(output);}catch(ArgumentException){}catch(InvalidDataException){}
                        }
                        return total+"Tinymist did not return a complete breakdown.\r\n"+output.Substring(0,Math.Min(2048,output.Length));
                    }
                    var report=new StringBuilder(log).AppendLine(output);
                    if(File.Exists(cov)){
                        var files=Writing.Json.Deserialize<Dictionary<string,object[]>>(Writing.Read(cov,16777216));
                        foreach(var item in files){
                            report.AppendLine(item.Key);
                            foreach(var range in item.Value)report.AppendLine("  "+Writing.Json.Serialize(range));
                            if(item.Value.Length==0)report.AppendLine("  No instrumented expressions");
                        }
                    }
                    return report.ToString();
                }
            }finally{
                if(File.Exists(cov))File.Delete(cov);
                foreach(var tmp in new[]{Path.GetDirectoryName(cov),dir}){
                    if(Directory.Exists(tmp)&&!Directory.EnumerateFileSystemEntries(tmp).Any())Directory.Delete(tmp);
                }
            }
        }
    }
}
