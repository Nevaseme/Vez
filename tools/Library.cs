// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Net.Http;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace TypstTools {
    internal sealed class Citation {
        internal string Key,Title,Author,Year,Doi,Raw,Attachment;
        internal bool Used;
        public override string ToString(){return Key+"   "+Title+"   "+Author+" "+Year;}
    }

    internal sealed class Library:ToolForm {
        readonly Writing w;
        readonly List<Citation> entries=new List<Citation>();
        readonly ListBox list=new ListBox{Dock=DockStyle.Fill,HorizontalScrollbar=true,IntegralHeight=false};
        readonly TextBox query=new TextBox{Width=295};
        readonly CheckBox unused=new CheckBox{Text="Uncited",AutoSize=true,Margin=new Padding(8,8,0,0)};
        readonly Dictionary<string,string> chapters;
        string bib;
        bool busy;
        const string Zotero="http://127.0.0.1:23119/api/users/0/items";
        static readonly Regex Header=new Regex(@"(?im)^[ \t]*@(?<type>[a-z]+)\s*[{(]\s*(?<key>[^\s,{}()]+)\s*,");
        static string Field(string raw,string name){
            var m=Regex.Match(raw,@"(?i),\s*"+name+@"\s*=\s*(?:\{((?:[^{}]|\{[^{}]*\})*)\}|""([^""]*)""|([^,\s}]+))");
            return Regex.Replace(m.Groups[1].Value+m.Groups[2].Value+m.Groups[3].Value,@"[\s{}]+"," ").Trim();
        }
        internal static string Doi(string s){
            var m=Regex.Match(s.Trim(),@"(?i)^(?:https?://(?:dx\.)?doi\.org/|doi:\s*)?(10\.\d{4,9}/[^\s""<>]+)$");
            return m.Groups[1].Value.TrimEnd('.',',').ToLowerInvariant();
        }
        internal static IEnumerable<Citation> Parse(string text){
            foreach(Match m in Header.Matches(text)){
                if(Regex.IsMatch(m.Groups["type"].Value,@"(?i)^(comment|string|preamble)$"))continue;
                int depth=1,i=m.Index+m.Length;bool quoted=false;
                bool paren=m.Value.Contains("(");
                for(;i<text.Length&&i<m.Index+524288;i++){
                    char c=text[i];
                    if(c=='\\'){i++;continue;}
                    if(c=='"'&&depth==1)quoted=!quoted;
                    if(quoted)continue;
                    if(c=='{')depth++;
                    if((c=='}'&&(!paren||depth>1))||(paren&&c==')'&&depth==1))depth--;
                    if(depth==0)break;
                }
                if(depth!=0)continue;
                string raw=text.Substring(m.Index,i+1-m.Index);
                yield return new Citation{Key=m.Groups["key"].Value,Title=Field(raw,"title"),Author=Field(raw,"author"),
                    Year=Field(raw,"year"),Doi=Doi(Field(raw,"doi")),Raw=raw};
            }
        }
        internal static string Unique(string key,IEnumerable<Citation> entries){
            string clean=Regex.Replace(key,@"[^a-zA-Z0-9_-]","").Trim('-','_');
            if(clean.Length==0)clean="ref";
            if(clean.Length>80)clean=clean.Substring(0,80);
            var taken=new HashSet<string>(entries.Select(x=>x.Key),StringComparer.OrdinalIgnoreCase);
            string candidate=clean;
            for(int n=2;taken.Contains(candidate);n++)candidate=clean+"-"+n;
            return candidate;
        }
        static string Normalize(string raw,string key){
            var hit=Header.Match(raw).Groups["key"];
            // Zotero exports can contain local attachment paths.
            return Regex.Replace(raw.Remove(hit.Index,hit.Length).Insert(hit.Index,key),
                @"(?im),\s*(?:file|local-url)\s*=\s*(?:\{[^{}]*\}|""[^""]*"")","");
        }
        internal static Citation Same(IEnumerable<Citation> items,Citation found){
            return items.FirstOrDefault(x=>found.Doi.Length!=0&&x.Doi==found.Doi||
                x.Title.Length!=0&&x.Title.Equals(found.Title,StringComparison.OrdinalIgnoreCase)&&x.Year==found.Year&&x.Author==found.Author);
        }
        static string GetWord(Writing w){
            int a=w.start,b=w.end;
            Func<char,bool> valid=c=>Char.IsLetterOrDigit(c)||"._:-".Contains(c);
            while(a>0&&valid(w.text[a-1]))a--;
            while(b<w.text.Length&&valid(w.text[b]))b++;
            return w.text.Substring(a,b-a).TrimStart('@').TrimEnd('.');
        }
        static string Bibliography(Writing source,string path,bool heading){
            string style="";
            // A document-wide set rule takes precedence over the editor's default.
            if(!Regex.IsMatch(source.text,@"(?m)^\s*#set\s+bibliography\s*\(")){
                switch(source.bibliographyStyle){
                    case "apa":style=", style: \"apa\"";break;
                    case "mla":style=", style: \"mla\"";break;
                    case "chicago":style=", style: \"chicago-author-date\"";break;
                }
            }
            return "#bibliography("+Program.Literal(source.Relative(path))+style+(heading?", title: none":"")+")";
        }
        internal static string FetchDoi(string doi){
            return Request(DoiUrl(doi),false).GetAwaiter().GetResult();
        }
        static string DoiUrl(string doi){
            return "https://doi.org/"+String.Join("/",doi.Split('/').Select(Uri.EscapeDataString));
        }
        // Only handle the exact text just pasted. Leave URLs in code and
        // comments alone. Never guess which library to modify.
        internal static string PasteDoi(Writing source,bool only,Func<string,string> fetch){
            string raw=source.Selected.Trim(),doi=Doi(raw);
            if(raw.Length>512||!Regex.IsMatch(doi,@"^10\.\d{4,9}/[-a-z0-9._;()/+:]+$")||
                doi.Split('/').Any(p=>p=="."||p==".."||p==""))return null;
            string prefix=source.text.Substring(0,source.start);
            string line=prefix.Substring(prefix.LastIndexOf('\n')+1);
            if(line.Contains("//")||line.Contains("\"")||line.Contains("`")||
               Regex.Matches(prefix,@"(?m)^\s*```").Count%2!=0)return null;
            var chapters=source.Chapters();
            var declarations=chapters.Values.SelectMany(s=>Regex.Matches(s,@"(?m)^\s*#bibliography\s*\(").Cast<Match>()).Count();
            var paths=Bibliographies(source,chapters);
            Program.Check(declarations<=1&&paths.Count<=1&&(declarations==0||paths.Count==1),
                "Choose the bibliography in Citations. The pasted DOI was kept.");
            bool create=declarations==0;
            Program.Check(!create||source.main==null||String.Equals(source.main,source.file,StringComparison.OrdinalIgnoreCase),
                "Insert the bibliography in the main document first.");
            string file=paths.FirstOrDefault()??Path.Combine(source.Dir,"refs.bib");
            Program.CheckPath(source.root,file);
            Program.Check(!source.IsDirty(file),"Save the bibliography before pasting a DOI.");
            var existing=File.Exists(file)?Parse(Writing.Read(file)).FirstOrDefault(x=>x.Doi==doi):null;
            string key;
            if(existing!=null)key=existing.Key;
            else{
                var records=Parse(fetch(doi)).Where(x=>x.Doi==doi).ToArray();
                Program.Check(records.Length==1,"No matching BibTeX record. The pasted DOI was kept.");
                Program.CheckPath(source.root,file);
                key=Append(file,records[0]);
            }
            string label=Regex.IsMatch(key,@"^[\w:-][\w.:-]*(?<!\.)$")?"<"+key+">":"label("+Program.Literal(key)+")";
            string cite=only?"#cite("+label+", form: none)":(label[0]=='<'?"@"+key:"#cite("+label+")");
            int from=source.start;
            if(from>0&&source.text[from-1]=='@')from--;
            if(!create)return source.Edit(from,source.end,cite);
            bool heading=Regex.IsMatch(prefix,@"(?im)^=+\s*(参考文献|references|bibliography)\s*\z");
            string appendix=Bibliography(source,file,heading);
            if(only&&heading)return source.Edit(from,source.end,cite+"\n"+appendix);
            return source.Edit(from,source.text.Length,cite+source.text.Substring(source.end)+"\n\n"+appendix+"\n");
        }
        static List<string> Bibliographies(Writing w,Dictionary<string,string> chapters){
            var targets=new List<string>();
            foreach(var pair in chapters){
                foreach(Match m in Regex.Matches(pair.Value,@"(?m)^\s*#bibliography\s*\(\s*""([^""]+\.bib)""")){
                    string path=w.Resolve(Path.GetDirectoryName(pair.Key),m.Groups[1].Value);
                    if(!targets.Contains(path))targets.Add(path);
                }
            }
            return targets;
        }
        internal Library(Writing context):base("Citations"){
            w=context;chapters=w.Chapters();
            var targets=Bibliographies(w,chapters);
            if(targets.Count==0)targets.AddRange(Directory.EnumerateFiles(w.Dir,"*.bib").Take(64));
            bib=targets.Count>1?Writing.Pick("Choose bibliography",targets):targets.FirstOrDefault()??Path.Combine(Path.GetDirectoryName(w.main??w.file),"refs.bib");
            Program.Check(!String.IsNullOrEmpty(bib),"No bibliography selected.");
            Program.CheckPath(w.root,bib);
            TopBar.Controls.Add(query);TopBar.Controls.Add(unused);
            Add(TopBar,"DOI / arXiv",()=>Fetch(false));Add(TopBar,"Zotero",()=>Fetch(true));
            Add(TopBar,"Import .bib",Import);Body.Controls.Add(list);
            AcceptButton=Add(Footer,"Cite",Insert,true);
            Add(Footer,"Open PDF",()=>Pdf(list.SelectedItem as Citation));
            if(w.Extension==".typ")Add(Footer,"Insert bibliography",()=>Done(w.Insert(Bibliography(w,bib,false))));
            list.SelectionMode=SelectionMode.MultiExtended;list.DoubleClick+=(s,e)=>Safe(Insert);
            query.TextChanged+=(s,e)=>Filter();unused.CheckedChanged+=(s,e)=>Filter();
            Shown+=(s,e)=>query.Focus();LoadEntries();
        }
        void LoadEntries(){
            entries.Clear();if(File.Exists(bib))entries.AddRange(Parse(Writing.Read(bib)));
            var refs=new HashSet<string>();
            foreach(var part in chapters.Values)
                foreach(Match match in Regex.Matches(Regex.Replace(part,@"(?m)//[^\n]*|"+"\x60[^\x60]*\x60",""),@"(?:@|#cite\(\s*<|\\cite\{)([\w:.-]+)"))
                    refs.Add(match.Groups[1].Value.TrimEnd('.'));
            foreach(var item in entries)item.Used=refs.Contains(item.Key);
            Filter();
        }
        void Filter(){
            list.BeginUpdate();list.Items.Clear();
            foreach(var entry in entries.Where(x=>(!unused.Checked||!x.Used)&&(x+" "+x.Doi).IndexOf(query.Text,StringComparison.OrdinalIgnoreCase)>=0))list.Items.Add(entry);
            if(list.Items.Count>0)list.SelectedIndex=0;list.EndUpdate();
            Status.Text=w.Relative(bib)+"   ·   "+list.Items.Count+" entries"+(unused.Checked?"   ·   Estimate from literal includes and saved chapters":"");
        }
        void Insert(){
            var keys=list.SelectedItems.Cast<Citation>().Select(c=>c.Key).ToArray();
            if(keys.Length==0)return;
            string value=String.Join(" ",keys.Select(k=>Regex.IsMatch(k,@"^[\w:-][\w.:-]*(?<!\.)$")?"@"+k:"#cite(label("+Program.Literal(k)+"))"));
            int from=w.start>0&&w.text[w.start-1]=='@'?w.start-1:w.start;
            bool declared=chapters.Values.Any(s=>Regex.IsMatch(s,@"(?m)^\s*#bibliography\s*\("));
            if(!declared&&w.Extension==".typ"&&(w.main==null||w.main==w.file)&&Writing.Confirm("Also add the bibliography at the end of this file?")){
                Done(w.Edit(from,w.text.Length,value+w.text.Substring(w.end)+"\n\n"+Bibliography(w,bib,false)+"\n"));return;
            }
            if(w.Extension!=".typ"){
                Program.Check(keys.All(k=>Regex.IsMatch(k,@"^[\w.:-]+$")),"Choose a citation key without special characters.");
                value=w.Extension==".tex"?@"\cite{"+String.Join(",",keys)+"}":"["+String.Join("; ",keys.Select(k=>"@"+k))+"]";
            }
            Done(w.Edit(from,w.end,value));
        }
        void Pdf(Citation item){
            if(item==null)return;
            string path=PdfPath(item.Key);
            if(!File.Exists(path)){
                using(var dlg=new OpenFileDialog{Title="Attach a PDF to "+item.Key,Filter="PDF|*.pdf",InitialDirectory=w.Dir}){
                    if(dlg.ShowDialog()!=DialogResult.OK)return;
                    if(!Writing.Confirm("Copy this PDF into the project as "+w.Relative(path)+"?"))return;
                    File.Copy(Program.LocalPath(dlg.FileName),path,false);
                }
            }
            Done(Writing.Json.Serialize(new{pdf=path}));
        }
        string PdfPath(string key){
            Program.Check(Regex.IsMatch(key,@"^[\w.-]{1,150}$"),"Unsupported attachment name.");
            return w.Resolve(Path.GetDirectoryName(bib),key+".pdf");
        }
        void Import(){
            using(var dlg=new OpenFileDialog{Filter="BibTeX|*.bib"}){
                if(dlg.ShowDialog()!=DialogResult.OK)return;
                Choose(Parse(Writing.Read(Program.LocalPath(dlg.FileName))).ToList());
            }
        }
        internal static string Append(string file,Citation item){
            using(var stream=new FileStream(file,FileMode.OpenOrCreate,FileAccess.ReadWrite,FileShare.Read)){
                Program.Check(stream.Length<8388608,"Bibliography too large.");
                string existing;
                using(var reader=new StreamReader(stream,Program.Utf8,false,4096,true))existing=reader.ReadToEnd();
                var all=Parse(existing).ToList();var old=Same(all,item);
                if(old!=null)return old.Key;
                string key=Unique(item.Key,all);
                var bytes=Program.Utf8.GetBytes((existing.Length>0?"\n\n":"")+Normalize(item.Raw,key)+"\n");
                long len=stream.Length;
                try{stream.Position=len;stream.Write(bytes,0,bytes.Length);stream.Flush(true);}
                catch{stream.SetLength(len);throw;}
                return key;
            }
        }
        void Choose(List<Citation> found){
            Program.Check(found.Count>0,"No matching BibTeX entries.");
            var choices=found.Select((x,i)=>(i+1)+". "+x).ToArray();
            var picked=choices.Length==1?choices[0]:Writing.Pick("Choose reference",choices);
            if(picked==null)return;
            var item=found[Array.IndexOf(choices,picked)];
            var same=Same(entries,item);string key;
            if(same!=null)key=same.Key;
            else{
                Program.Check(!w.IsDirty(bib),"Save the bibliography and try again.");
                if(!Writing.Confirm("Add to "+w.Relative(bib)+"?\n\n"+item))return;
                Program.CheckPath(w.root,bib);key=Append(bib,item);
            }
            if(item.Attachment!=null){
                var path=PdfPath(key);
                if(!File.Exists(path)&&Writing.Confirm("Copy the attached PDF into this project?\n"+item.Attachment))File.Copy(item.Attachment,path,false);
            }
            unused.Checked=false;query.Clear();LoadEntries();list.ClearSelected();
            list.SelectedItem=entries.Find(x=>x.Key==key);
            Status.Text=(same==null?"Added ":"Already in library: ")+key;
        }
        internal static async Task<string> Request(string url,bool local){
            if(!local)System.Net.ServicePointManager.SecurityProtocol=System.Net.SecurityProtocolType.Tls12;
            using(var http=new HttpClient(new HttpClientHandler{UseProxy=!local,AllowAutoRedirect=!local,MaxAutomaticRedirections=4})){
                http.Timeout=TimeSpan.FromSeconds(local?5:15);http.MaxResponseContentBufferSize=2097152;
                http.DefaultRequestHeaders.UserAgent.ParseAdd("Vez/0.2");
                if(!local)http.DefaultRequestHeaders.Accept.ParseAdd("application/x-bibtex");
                return await http.GetStringAsync(url).ConfigureAwait(false);
            }
        }
        static async Task<Citation> LookupZotero(string s){
            var json=await Request(Zotero+"/top?limit=30&q="+Uri.EscapeDataString(s),true);
            var items=Writing.Json.Deserialize<Dictionary<string,object>[]>(json);
            var choices=items.Where(i=>i.ContainsKey("data")&&i.ContainsKey("key")&&Regex.IsMatch((string)i["key"],"^[A-Z0-9]{8}$"))
                .Select(i=>{
                    var data=(Dictionary<string,object>)i["data"];
                    object title,creator;
                    data.TryGetValue("title",out title);
                    var meta=i.ContainsKey("meta")?(Dictionary<string,object>)i["meta"]:new Dictionary<string,object>();
                    meta.TryGetValue("creatorSummary",out creator);
                    return i["key"]+"    "+title+"    "+creator;
                }).ToArray();
            Program.Check(choices.Length>0,"No Zotero items found.");
            var chosen=Writing.Pick("Zotero",choices);if(chosen==null)return null;
            string url=Zotero+"/"+chosen.Substring(0,8);
            var citation=Parse(await Request(url+"?format=bibtex",true)).FirstOrDefault();
            Program.Check(citation!=null,"Zotero returned no BibTeX.");
            try{
                var children=Writing.Json.Deserialize<Dictionary<string,object>[]>(await Request(url+"/children?itemType=attachment&limit=15",true));
                foreach(var child in children){
                    var data=(Dictionary<string,object>)child["data"];
                    if(!data.ContainsKey("contentType")||(string)data["contentType"]!="application/pdf"||!Regex.IsMatch((string)child["key"],"^[A-Z0-9]{8}$"))continue;
                    var location=new Uri((await Request(Zotero+"/"+child["key"]+"/file/view/url",true)).Trim());
                    if(!location.IsFile||location.IsUnc||!String.Equals(Path.GetExtension(location.LocalPath),".pdf",StringComparison.OrdinalIgnoreCase))continue;
                    if(File.Exists(location.LocalPath)){citation.Attachment=location.LocalPath;break;}
                }
            }catch(Exception e){System.Diagnostics.Debug.WriteLine(e.Message);}
            return citation;
        }
        async void Fetch(bool local){
            string s=query.Text.Trim();if(busy)return;
            if(s.Length==0){query.Focus();Status.Text=local?"Type a title or author and choose Zotero.":"Enter a DOI or arXiv identifier.";return;}
            busy=true;TopBar.Enabled=false;Status.Text="Searching…";
            try{
                if(local){
                    var item=await LookupZotero(s);
                    if(!IsDisposed&&item!=null)Choose(new List<Citation>{item});
                }else{
                    if(Regex.IsMatch(s,@"^(?:https://arxiv\.org/(?:abs|pdf)/|arXiv:)?\d{4}\.\d{4,5}(?:v\d+)?(?:\.pdf)?$",RegexOptions.IgnoreCase))
                        s="10.48550/arXiv."+Regex.Match(s,@"\d{4}\.\d{4,5}").Value;
                    string doi=Doi(s);Program.Check(doi.Length>0,"Enter a DOI or an arXiv identifier.");
                    var existing=entries.Find(x=>x.Doi==doi);
                    if(existing!=null){query.Clear();unused.Checked=false;list.ClearSelected();list.SelectedItem=existing;Status.Text="Already in library";return;}
                    string body=await Request(DoiUrl(doi),false);
                    if(!IsDisposed)Choose(Parse(body).ToList());
                }
            }catch(Exception e){if(!IsDisposed)Status.Text=(local?"Enable the Zotero local API. ":"")+e.GetBaseException().Message;}
            finally{busy=false;if(!IsDisposed)TopBar.Enabled=true;}
        }
        public static string Run(Writing w,string mode){
            using(var f=new Library(w)){
                if(mode=="uncited")f.unused.Checked=true;
                if(mode=="reference"){
                    string key=GetWord(w);var item=f.entries.Find(x=>x.Key==key);
                    Program.Check(item!=null,"Place the cursor on a citation key.");f.Pdf(item);return f.Result;
                }
                return f.ShowDialog()==DialogResult.OK?f.Result:null;
            }
        }
    }
}
