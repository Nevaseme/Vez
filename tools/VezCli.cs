// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.RegularExpressions;
using System.Web.Script.Serialization;

namespace TypstTools {
    // The parser, --help and the two manual tables use this same catalog.
    internal sealed class VezCli {
        sealed class Command {
            internal string Name,Argument,Description;
            internal string[] Flags;
            internal Command(string name,string argument,string flags,string description){
                Name=name;Argument=argument;Flags=flags.Split(' ');Description=description;
            }
        }
        sealed class Option {
            internal string Name,Alias,Value,Description;
            internal bool Repeat;
            internal Option(string name,string alias,string value,bool repeat,string description){
                Name=name;Alias=alias;Value=value;Repeat=repeat;Description=description;
            }
            internal string Syntax {get{return (Alias==""?"":Alias+", ")+Name+(Value==""?"":" "+Value);}}
        }
        static readonly Command[] Commands={
            new Command("open","PATH","--json","Open a file or folder in Vez."),
            new Command("preview","SOURCE","--json","Open a Typst file and request its preview."),
            new Command("compile","SOURCE","--output --root --input --font-path --ignore-system-fonts --json","Write a PDF after successful compilation."),
            new Command("check","SOURCE","--root --input --font-path --ignore-system-fonts --layout --json","Compile without publishing a PDF. Report diagnostics."),
            new Command("inspect","PDF","--layout --json","Read page count and bookmarks. Optionally check layout."),
            new Command("refs","SOURCE","--root --bib --unused --json","List BibTeX entries and their use in the source."),
            new Command("outline","SOURCE","--root --json","List source headings in include order."),
            new Command("stats","SOURCE","--root --input --font-path --ignore-system-fonts --json","Count pages, characters and words in the typeset document.")
        };
        static readonly Option[] Options={
            new Option("--output","-o","PDF",false,"Destination. Default: replace the source extension with .pdf."),
            new Option("--root","","DIR",false,"Project root. Default: the source directory."),
            new Option("--input","","KEY=VALUE",true,"Pass a string in sys.inputs. Use a different key each time."),
            new Option("--font-path","","DIR",true,"Search an additional font directory."),
            new Option("--ignore-system-fonts","","",false,"Disable system font discovery."),
            new Option("--layout","","",false,"Report possible layout issues with page numbers."),
            new Option("--bib","","BIB",true,"Use these .bib files instead of detecting bibliography calls."),
            new Option("--unused","","",false,"List only entries without a recognized citation."),
            new Option("--json","","",false,"Write one UTF-8 JSON object to stdout."),
            new Option("--help","-h","",false,"Show global or command help."),
            new Option("--version","-V","",false,"Print the active Vez version."),
            new Option("--","","",false,"Treat the remaining argument as a path.")
        };
        sealed class Usage:Exception {internal Usage(string message):base(message){}}
        sealed class Diagnostic {
            public string severity,message,file;
            public int? line,column,page;
        }
        readonly Dictionary<string,List<string>> values=new Dictionary<string,List<string>>();
        readonly List<Diagnostic> diagnostics=new List<Diagnostic>();
        readonly List<string> lines=new List<string>();
        Command cmd;
        string file,root;
        object result;
        bool Has(string flag){return values.ContainsKey(flag);}
        IEnumerable<string> Many(string flag){return Has(flag)?(IEnumerable<string>)values[flag]:Enumerable.Empty<string>();}
        static string Full(string path){
            if(String.IsNullOrWhiteSpace(path)||path.IndexOf(':',Math.Min(path.Length,2))>=0||path.Contains("\""))
                throw new Usage("Expected a local path.");
            return Program.LocalPath(Path.GetFullPath(path));
        }
        static void RequireFile(string path,string extension){
            if(!String.Equals(Path.GetExtension(path),extension,StringComparison.OrdinalIgnoreCase))
                throw new Usage("Expected a "+extension+" file: "+path);
            if(!File.Exists(path))throw new FileNotFoundException("File not found: "+path);
        }
        static void Help(Command command){
            if(command==null){
                Console.WriteLine("Usage: vez COMMAND PATH [OPTIONS]\n       vez --help | --version\n");
                foreach(var c in Commands)Console.WriteLine("  {0,-18} {1}",c.Name+" "+c.Argument,c.Description);
                Console.WriteLine("\nRun vez COMMAND --help for options. SOURCE is a saved .typ file.");
            }else{
                Console.WriteLine("Usage: vez {0} {1} [OPTIONS]\n{2}\n",command.Name,command.Argument,command.Description);
            }
            foreach(var o in Options){
                if(command==null?o.Name=="--version"||o.Name=="--help":
                    command.Flags.Contains(o.Name)||o.Name=="--help"||o.Name=="--")
                    Console.WriteLine("  {0,-23} {1}{2}",o.Syntax,o.Description,o.Repeat?" Repeatable.":"");
            }
        }
        void Parse(string[] args){
            cmd=Commands.FirstOrDefault(c=>c.Name==args[0]);
            if(cmd==null)throw new Usage("Unknown command: "+args[0]+". Run vez --help.");
            string path=null;
            bool literal=false;
            for(int i=1;i<args.Length;i++){
                string key=args[i];
                if(!literal&&key=="--"){
                    if(i!=args.Length-2)throw new Usage("Supply exactly one path after --.");
                    literal=true;continue;
                }
                if(literal||!key.StartsWith("-",StringComparison.Ordinal)){
                    if(path!=null)throw new Usage("Expected exactly one path.");
                    path=key;continue;
                }
                var opt=Options.FirstOrDefault(o=>o.Name==key||o.Alias==key);
                if(opt==null||!cmd.Flags.Contains(opt.Name))throw new Usage("Unknown option for "+cmd.Name+": "+key);
                if(!Has(opt.Name))values.Add(opt.Name,new List<string>());
                else if(!opt.Repeat)throw new Usage("Repeated option: "+key);
                if(opt.Value!=""){
                    if(++i>=args.Length||String.IsNullOrWhiteSpace(args[i])||args[i].StartsWith("-"))
                        throw new Usage("Expected "+opt.Value+" after "+key+".");
                    values[opt.Name].Add(args[i]);
                }
            }
            if(path==null)throw new Usage("Missing "+cmd.Argument+". Run vez "+cmd.Name+" --help.");
            file=Full(path);
            if(cmd.Name=="open"){
                if(!File.Exists(file)&&!Directory.Exists(file))throw new FileNotFoundException("Path not found: "+file);
                return;
            }
            RequireFile(file,cmd.Name=="inspect"?".pdf":".typ");
            root=Has("--root")?Full(Many("--root").Single()):Path.GetDirectoryName(file);
            Program.CheckPath(root,file);
        }
        string editor,profile;
        public static int Run(string[] args,string version,string editor,string profile){
            Console.OutputEncoding=new UTF8Encoding(false);
            var cli=new VezCli{editor=editor,profile=profile};
            int status=0;
            bool json=args.TakeWhile(x=>x!="--").Contains("--json");
            try{
                if(args.Length==0||args.Length==1&&(args[0]=="--help"||args[0]=="-h")){Help(null);return 0;}
                if(args.Length==1&&(args[0]=="--version"||args[0]=="-V")){
                    Console.WriteLine("Vez "+version);return 0;
                }
                if(args.Length==2&&(args[1]=="--help"||args[1]=="-h")&&Commands.Any(c=>c.Name==args[0])){
                    Help(Commands.Single(c=>c.Name==args[0]));return 0;
                }
                cli.Parse(args);
                cli.Execute();
                if(cli.diagnostics.Any(d=>d.severity=="error"))status=1;
                if(json){
                    var payload=new {command=args[0],ok=status==0,cli.file,cli.result,cli.diagnostics};
                    Console.WriteLine(new JavaScriptSerializer{MaxJsonLength=16777216}.Serialize(payload));
                    return status;
                }
            }catch(Exception e){
                status=e is Usage?2:1;
                cli.diagnostics.Add(new Diagnostic{severity="error",message=e.Message,file=cli.file});
                if(json){
                    Console.WriteLine(new JavaScriptSerializer{MaxJsonLength=16777216}.Serialize(new {
                        command=args.FirstOrDefault(),ok=false,cli.file,result=(object)null,cli.diagnostics
                    }));
                    return status;
                }
            }
            foreach(string line in cli.lines)Console.WriteLine(line);
            foreach(var d in cli.diagnostics){
                string location=d.page.HasValue?" (page "+d.page+")":d.line.HasValue?":"+d.line+":"+d.column:"";
                Console.Error.WriteLine((d.file==null?"":d.file+location+": ")+d.severity+": "+d.message);
            }
            return status;
        }
        void Execute(){
            switch(cmd.Name){
                case "open":case "preview":Open();break;
                case "outline":
                    var headings=new Manuscript(file,root,Manuscript.Purpose.Outline).Headings;
                    var outline=headings.Select(h=>new {file=h.FileName,line=h.Line+1,
                        level=h.Level,title=h.Label.TrimStart()}).ToList();
                    result=new {headings=outline};
                    foreach(var h in outline)lines.Add(h.file+":"+h.line+" "+new string('=',h.level)+" "+h.title);
                    break;
                case "refs":References();break;
                case "inspect":
                    using(var book=new NativePdf.Book(file)){
                        var bookmarks=book.Outline();
                        result=new {pages=book.Count,bookmarks=bookmarks.Select(b=>new {title=b.Title.Trim(),page=b.Page}).ToArray()};
                        lines.Add("Pages: "+book.Count);
                        foreach(var b in bookmarks)lines.Add(b.ToString());
                        if(Has("--layout"))Layout(book,file);
                    }
                    break;
                default:Compile();break;
            }
        }
        void Layout(NativePdf.Book book,string source){
            for(int i=0;i<book.Count;i++){
                string issue=book.Inspect(i);
                if(issue.Length>0)diagnostics.Add(new Diagnostic{severity="warning",file=source,page=i+1,message=issue});
            }
        }
        void Open(){
            if(String.IsNullOrEmpty(editor)||String.IsNullOrEmpty(profile)||!File.Exists(editor))
                throw new IOException("Activate Vez before opening a document.");
            bool preview=cmd.Name=="preview";
            var start=new ProcessStartInfo(Path.Combine(Program.ToolDir,@"bin\zed.exe"),
                "--classic --zed "+Program.QuoteArg(editor)+" --user-data-dir "+Program.QuoteArg(profile)+
                (preview?" --vez-preview":"")+" -- "+Program.QuoteArg(file)){
                UseShellExecute=false,RedirectStandardError=true,RedirectStandardOutput=true,
                StandardErrorEncoding=Encoding.UTF8,RedirectStandardInput=true};
            foreach(string key in new[]{"ZED_FORCE_CLI_MODE","ZED_SERVER_URL","ZED_ASKPASS_SOCKET"})
                start.EnvironmentVariables.Remove(key);
            start.EnvironmentVariables["ZED_TYPST_MANAGED"]="1";
            using(var child=Process.Start(start)){
                child.StandardInput.Close();
                var errors=child.StandardError.ReadToEndAsync();
                var output=child.StandardOutput.ReadToEndAsync();
                Wait(child,60000);
                string message=errors.Result.Trim();
                if(child.ExitCode!=0)throw new IOException(message.Length==0?"Editor did not accept the request.":message);
                output.Wait();
            }
            result=new {requested=cmd.Name};lines.Add(file);
        }
        static void Wait(Process child,int timeout){
            if(!child.WaitForExit(timeout)){
                try{child.Kill();child.WaitForExit();}catch(InvalidOperationException){}
                throw new TimeoutException("Timed out waiting for "+Path.GetFileName(child.StartInfo.FileName)+".");
            }
        }
        void References(){
            var refs=new Manuscript.Citations{Explicit=Has("--bib")};
            new Manuscript(file,root,Manuscript.Purpose.Outline,refs);
            foreach(var bib in Many("--bib"))refs.Files.Add(Full(bib));
            if(refs.Files.Count==0)throw new IOException("No literal BibTeX bibliography found. Use --bib FILE.");
            var entries=new List<object>();
            long size=0;
            foreach(string bib in refs.Files.OrderBy(s=>s,StringComparer.OrdinalIgnoreCase)){
                RequireFile(bib,".bib");
                Program.CheckPath(root,bib);
                size+=new FileInfo(bib).Length;
                Program.Check(size<=32*1024*1024,"Bibliographies exceed 32 MiB.");
                foreach(var entry in Library.Parse(Writing.Read(bib))){
                    bool used=refs.Keys.Contains(entry.Key);
                    if(used&&Has("--unused"))continue;
                    entries.Add(new {file=bib,key=entry.Key,title=entry.Title,used});
                    lines.Add((used?"used   ":"unused ")+entry.Key+"  "+entry.Title);
                }
            }
            result=new {entries};
            if(entries.Count==0)lines.Add("No matching entries.");
        }
        string CompilerOptions(){
            var inputs=new Dictionary<string,string>();
            foreach(var input in Many("--input")){
                int i=input.IndexOf('=');
                if(i<=0||String.IsNullOrWhiteSpace(input.Substring(0,i))||inputs.ContainsKey(input.Substring(0,i)))
                    throw new Usage("Expected a distinct KEY=VALUE for each --input.");
                inputs.Add(input.Substring(0,i),input.Substring(i+1));
            }
            string[] fonts=Many("--font-path").Select(Full).ToArray();
            foreach(string dir in fonts)if(!Directory.Exists(dir))throw new DirectoryNotFoundException("Font directory not found: "+dir);
            Compilation.Current=new Compilation{inputs=inputs,fonts=fonts,system=!Has("--ignore-system-fonts")};
            return Compilation.Arguments(root);
        }
        void ParseDiagnostics(string text){
            Diagnostic current=null;
            foreach(string line in text.Split('\n')){
                var title=Regex.Match(line,@"^(error|warning|help|hint): (.+)");
                if(title.Success){
                    current=new Diagnostic{severity=title.Groups[1].Value,message=title.Groups[2].Value.TrimEnd()};
                    diagnostics.Add(current);
                }else if(current!=null){
                    var pos=Regex.Match(line,@"^\s*┌─\s+(.+):(\d+):(\d+)\s*$");
                    if(!pos.Success)continue;
                    current.file=pos.Groups[1].Value;
                    current.line=Int32.Parse(pos.Groups[2].Value);
                    // Bundled Tinymist prints a 1-based line and a 0-based Unicode column.
                    current.column=Int32.Parse(pos.Groups[3].Value)+1;
                    current=null;
                }
            }
        }
        void Compile(){
            bool publish=cmd.Name=="compile";
            string target=Has("--output")?Full(Many("--output").Single()):Path.ChangeExtension(file,".pdf");
            if(!String.Equals(Path.GetExtension(target),".pdf",StringComparison.OrdinalIgnoreCase))throw new Usage("Output must end in .pdf.");
            string dir=publish?Path.GetDirectoryName(target):Path.GetTempPath();
            if(!Directory.Exists(dir))throw new DirectoryNotFoundException("Directory not found: "+dir);
            string pending=Path.Combine(dir,".vez-"+Guid.NewGuid().ToString("N")+".pdf");
            string args="compile"+CompilerOptions()+" --root "+Program.QuoteArg(root)+" "+
                Program.QuoteArg(file)+" "+Program.QuoteArg(pending);
            var start=new ProcessStartInfo(Manuscript.Runtime,args){
                WorkingDirectory=Path.GetDirectoryName(Manuscript.Runtime),UseShellExecute=false,CreateNoWindow=true,
                RedirectStandardError=true,RedirectStandardOutput=true,StandardErrorEncoding=Encoding.UTF8};
            try{
                using(var child=Process.Start(start)){
                    var stderr=child.StandardError.ReadToEndAsync();
                    var stdout=child.StandardOutput.ReadToEndAsync();
                    Wait(child,120000);
                    stdout.Wait();
                    string text=stderr.Result.Trim();
                    ParseDiagnostics(text);
                    if(diagnostics.Any(d=>d.severity=="error"))return;
                    if(child.ExitCode!=0||!File.Exists(pending)||new FileInfo(pending).Length==0)
                        throw new IOException(text.Length>0?text:"Tinymist produced no PDF.");
                }
                if(publish){
                    if(File.Exists(target)){
                        Program.Check((File.GetAttributes(target)&FileAttributes.ReparsePoint)==0,"Refusing to replace a link.");
                        File.Replace(pending,target,null);
                    }else File.Move(pending,target);
                    result=new {output=target};lines.Add(target);
                }else if(cmd.Name=="stats"||Has("--layout")){
                    using(var book=new NativePdf.Book(pending)){
                        if(cmd.Name=="stats"){
                            long characters=0,words=0;
                            for(int i=0;i<book.Count;i++){
                                string text=book.Text(i);
                                characters+=text.Count(c=>!Char.IsWhiteSpace(c)&&!Char.IsLowSurrogate(c));
                                words+=NativePdf.WordCount(text);
                            }
                            result=new {pages=book.Count,characters,words};
                            lines.Add("Pages: "+book.Count+"  Characters: "+characters+"  Words: "+words);
                        }else{
                            Layout(book,file);
                            result=new {pages=book.Count};
                            lines.Add("Compiled "+book.Count+" pages.");
                        }
                    }
                }else lines.Add("Compilation succeeded.");
            }finally{if(File.Exists(pending))File.Delete(pending);}
        }
    }
}
