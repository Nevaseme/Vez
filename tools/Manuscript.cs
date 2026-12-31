// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.RegularExpressions;

namespace TypstTools {
    internal sealed class Heading {
        internal string FileName,Label;
        internal int Line,Level;
        public override string ToString(){return Label+"     ·     "+Path.GetFileName(FileName)+"  "+(Line+1);}
    }
    internal sealed class Manuscript {
        internal enum Purpose { Document, Outline }
        readonly Purpose purpose;
        readonly Citations citations;
        // Optional collector for the CLI. Reuse the same include walk and
        // skip strings, comments and raw examples exactly as the outline does.
        internal sealed class Citations {
            internal readonly HashSet<string> Files=new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            internal readonly HashSet<string> Keys=new HashSet<string>(StringComparer.Ordinal);
            internal bool Explicit;
            internal readonly Regex Bibliography=new Regex(@"\bbibliography\s*\(\s*$");
            // Vez inserts label("...") for keys such as a/b. Only recognize a
            // complete literal first argument, without escapes or expressions.
            readonly Regex cite=new Regex(@"\G(?:(?:@|#cite\s*\(\s*<)([\w:.-]+)|"+
                @"#cite\s*\(\s*label\s*\(\s*""([^\s""\\]+)""\s*\)\s*[,)])");
            internal void Read(string text,int i){
                if(text[i]!='@'&&text[i]!='#')return;
                int slashes=0;
                for(int j=i-1;j>=0&&text[j]=='\\';j--)slashes++;
                if(slashes%2!=0)return;
                var m=cite.Match(text,i);
                if(m.Success)Keys.Add(m.Groups[2].Success?m.Groups[2].Value:m.Groups[1].Value.TrimEnd('.'));
            }
        }
        readonly string source;
        readonly HashSet<string> sources=new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        readonly HashSet<string> assets=new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        internal readonly List<Heading> Headings=new List<Heading>();
        readonly StringBuilder stamp=new StringBuilder("zt-pdf-2");
        readonly string root;
        long sourceSize;
        bool safeCache=true;
        static readonly Regex HeadingLine=new Regex(@"^\s*(=+)\s+(.+?)\s*$");
        static readonly Regex Include=new Regex(@"(?:^|[#;{(\s])(?:include|import)\s*$");
        static readonly Regex Dependency=new Regex(@"(?:include|import)\s+(?![\s""])|\b(?:read|csv|json|yaml|xml|bibliography|image)\s*\(\s*(?![\s""])|\b(?:datetime\.today|sys\.inputs)\b");
        static string Parent(string path){return Path.GetDirectoryName(path);}
        internal Manuscript(string file,string root,Purpose purpose=Purpose.Document,Citations citations=null){
            this.citations=citations;
            this.root=root;
            this.source=file;
            this.purpose=purpose;
            Scan(file,0);
        }
        // Ignore quoted strings, comments and raw examples when walking delimiters.
        static int Skip(string text,int i){
            char c=text[i];
            if(c=='"'){
                for(int j=i+1;j<text.Length;j++){
                    if(text[j]=='\\')j++;
                    else if(text[j]=='"')return j+1;
                }
                return text.Length;
            }
            if(c=='\u0060'){
                int j=i+1;while(j<text.Length&&text[j]==c)j++;
                int at=text.IndexOf(text.Substring(i,j-i),j,StringComparison.Ordinal);
                return at<0?text.Length:at+j-i;
            }
            if(c=='/'&&i+1<text.Length){
                if(text[i+1]=='/'){
                    int at=text.IndexOf('\n',i+2);return at<0?text.Length:at;
                }
                if(text[i+1]=='*'){
                    int depth=1;
                    for(int j=i+2;j+1<text.Length;j++){
                        if(text[j]=='/'&&text[j+1]=='*'){depth++;j++;}
                        else if(text[j]=='*'&&text[j+1]=='/'){if(--depth==0)return j+2;j++;}
                    }
                    return text.Length;
                }
            }
            return i;
        }
        string Resolve(string file,string literal){
            if(String.IsNullOrWhiteSpace(literal)||literal.Length>1000||literal.StartsWith("@")||
                literal.IndexOfAny(new[]{'\\',':','?','*','<','>','|','"','\n','\r','\0'})>=0||literal.StartsWith("//"))return null;
            string path;
            try{
                path=Path.GetFullPath(Path.Combine(literal.StartsWith("/")?root:Parent(file),literal.TrimStart('/').Replace('/','\\')));
                if(!Program.Inside(root,path)||!File.Exists(path))return null;
                Program.CheckPath(root,path);
            }catch(Exception){return null;}
            return path;
        }
        void Scan(string file,int depth){
            if(!sources.Add(file))return;
            Program.Check(depth<96&&sources.Count<=1500,"参照ファイルが多すぎます。");
            Program.CheckPath(root,file);
            sourceSize+=new FileInfo(file).Length;
            Program.Check(sourceSize<32*1024*1024,"原稿の合計サイズが 32 MiB を超えています。");
            string raw=File.ReadAllText(file,Program.Utf8);
            bool outline=purpose==Purpose.Outline;
            if(!outline){
                stamp.Append('\n').Append(file).Append(':').Append(Program.Hash(raw));
                if(safeCache&&Dependency.IsMatch(raw))safeCache=false;
            }
            int row=0,start=0;
            for(int i=0;i<raw.Length;){
                if(citations!=null)citations.Read(raw,i);
                if(outline&&citations==null&&i==start&&Headings.Count<20000){
                    int end=raw.IndexOf('\n',i);if(end<0)end=raw.Length;
                    var h=HeadingLine.Match(raw.Substring(i,end-i));
                    if(h.Success)Headings.Add(new Heading{FileName=file,Line=row,Level=h.Groups[1].Length,
                        Label=new string(' ',Math.Min(36,(h.Groups[1].Length-1)*4))+h.Groups[2].Value});
                }
                int next=Skip(raw,i);
                if(next>i&&raw[i]=='"'&&next-i>=2){
                    bool module=Include.IsMatch(raw.Substring(Math.Max(start,i-50),i-Math.Max(start,i-50)));
                    if(module||!outline)ScanLiteral(file,depth,raw,i,next,module);
                    else if(citations!=null&&!citations.Explicit&&citations.Bibliography.IsMatch(raw.Substring(Math.Max(0,i-96),Math.Min(i,96)))){
                        string path=Resolve(file,raw.Substring(i+1,next-i-2));
                        Program.Check(path!=null&&path.EndsWith(".bib",StringComparison.OrdinalIgnoreCase),
                            "Expected a readable .bib bibliography. Use --bib to specify a BibTeX file.");
                        citations.Files.Add(path);
                    }
                }
                if(next==i)next++;
                for(;i<next;i++)if(raw[i]=='\n'){row++;start=i+1;}
            }
        }

        void ScanLiteral(string file,int depth,string raw,int i,int next,bool module){
            string literal=raw.Substring(i+1,next-i-2);
            if(!module&&!Regex.IsMatch(raw.Substring(Math.Max(0,i-96),Math.Min(i,96)),@"\b(?:read|image|csv|json|yaml|toml|xml|bibliography|cbor)\s*\(\s*$")
                &&!Regex.IsMatch(literal,@"\.(?:typ|bib|yml|yaml|csl|png|svg|gif|jpe?g|webp|pdf|bmp|csv|tsv|json|toml|xml|cbor)$",RegexOptions.IgnoreCase))return;
            string path=Resolve(file,literal);
            if(path==null){
                if(module&&!literal.StartsWith("@"))safeCache=false;
                return;
            }
            if(module&&String.Equals(Path.GetExtension(path),".typ",StringComparison.OrdinalIgnoreCase)){
                Scan(path,depth+1);
            }else if(purpose!=Purpose.Outline&&assets.Add(path)){
                var info=new FileInfo(path);
                stamp.Append('\n').Append(path).Append(':').Append(info.Length).Append(':').Append(info.LastWriteTimeUtc.Ticks);
            }
        }

        static void Cleanup(string directory){
            var info=new DirectoryInfo(directory);
            var entries=info.GetFiles().Where(f=>Regex.IsMatch(f.Name,@"^[a-f0-9]{64}-[a-f0-9]{32}(?:\.pdf|-\d+\.png)$"))
                .OrderByDescending(f=>f.LastWriteTimeUtc).ToList();
            long used=0;
            foreach(var f in entries){
                used+=f.Length;
                if(used<=256L*1024*1024&&f.LastWriteTimeUtc>DateTime.UtcNow.AddDays(-14))continue;
                if(f.LastWriteTimeUtc>DateTime.UtcNow.AddMinutes(-15))continue;
                try{f.Delete();}catch(IOException){}catch(UnauthorizedAccessException){}
            }
        }
        internal static string Runtime {get{return Path.GetFullPath(Path.Combine(Program.ToolDir,@"..\runtime\tinymist.exe"));}}
        internal static string Compile(string file,string root,bool force){
            return new Manuscript(file,root).Compile(force);
        }
        string Compile(bool force){
            string file=source,root=this.root;
            string runtime=Runtime;
            Program.Check(File.Exists(runtime),"同梱の Tinymist が見つかりません。");
            string version=new FileInfo(runtime).LastWriteTimeUtc.Ticks.ToString();
            string options=Compilation.Arguments(root);
            string prefix=Program.Hash(options+"\n"+root+"\n"+file+"\n"+version+"\nFalse\n0\n"+stamp)+"-";
            string store=Directory.CreateDirectory(Program.Cache).FullName;
            try{Cleanup(store);}catch(IOException){}catch(UnauthorizedAccessException){}
            if(!force&&safeCache){
                var cached=new DirectoryInfo(store).GetFiles(prefix+"*.pdf").Where(f=>f.Length>0)
                    .OrderByDescending(f=>f.LastWriteTimeUtc).FirstOrDefault();
                if(cached!=null)return cached.FullName;
            }
            string nonce=Guid.NewGuid().ToString("N");
            string part=Path.Combine(store,"pending-"+nonce+".pdf");
            string output=Path.Combine(store,prefix+nonce+".pdf");
            try{
                var cmd=new ProcessStartInfo(runtime,"compile"+options+" --root "+Program.QuoteArg(root)+" "+Program.QuoteArg(file)+" "+Program.QuoteArg(part)){
                    WorkingDirectory=Path.GetDirectoryName(runtime),UseShellExecute=false,CreateNoWindow=true,
                    RedirectStandardError=true,RedirectStandardOutput=true,StandardErrorEncoding=Encoding.UTF8};
                using(var child=Process.Start(cmd)){
                    var stdout=child.StandardOutput.ReadToEndAsync();
                    var error=child.StandardError.ReadToEndAsync();
                    if(!child.WaitForExit(120000)){
                        child.Kill();throw new TimeoutException("PDF の生成がタイムアウトしました。");
                    }
                    stdout.GetAwaiter().GetResult();
                    string message=error.GetAwaiter().GetResult().Trim();
                    Program.Check(child.ExitCode==0&&File.Exists(part)&&new FileInfo(part).Length>0,
                        message.Length==0?"PDF の生成に失敗しました。":message.Substring(0,Math.Min(2048,message.Length)));
                }
                File.Move(part,output);
                return output;
            }finally{
                if(File.Exists(part))File.Delete(part);

            }
        }
    }
}
