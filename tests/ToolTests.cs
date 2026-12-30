// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.IO;
using System.Collections.Generic;
using System.Linq;
using System.Drawing;
using System.Windows.Forms;
namespace TypstTools {
    internal static class Tests {
        static void Assert(bool ok,string message){if(!ok)throw new Exception(message);}
        sealed class TestReport:Tinymist.ReportBox {
            internal bool SelectWithShortcut(){
                var msg=new Message();
                return base.ProcessCmdKey(ref msg,Keys.Control|Keys.A);
            }
        }
        static void TestFigures(string root,string file) {
            const string cells="#table(\n  columns: 2,\n  [#text(\"名前\")], [#text(\"値\")],\n  [#text(\"改\\n行\")], [#text(\"a\\\"b\")],\n)";
            const string wrapper="#move(dx: 6.00mm, dy: 3.00mm)[#block(width: 50.00%)[#scale(50.00%, reflow: true, origin: top + left)[// vez-layout\n";
            string manuscript="本文\n"+wrapper+cells+"\n]]]\n末尾";
            int start,end;
            var grid=GridEdit.At(manuscript,manuscript.IndexOf("名前"),out start,out end);
            Assert(grid!=null&&grid.rows[1][0]=="改\n行"&&grid.rows[1][1]=="a\"b"&&!grid.header&&
                manuscript.Substring(start,end-start)==cells,"pasted table can reopen inside layout");
            Assert(grid.Source(true)==cells,"plain grid retains a single source of cell data");
            Assert(GridEdit.At(cells.Replace("\n  ","\n    "),0,out start,out end)!=null,"reopen indented cells");
            grid.rows[1][0]="updated";grid.rows.Add(new[]{"A","1"});
            var edited=manuscript.Remove(start,end-start).Insert(start,grid.Source(true));
            Assert(GridEdit.At(edited,edited.IndexOf("updated"),out start,out end).rows.Count==3,"edit placed grid");
            Assert(GridEdit.At(cells.Replace("値","新しい値"),4,out start,out end).rows[0][1]=="新しい値","reopen hand-edited cell");
            Assert(GridEdit.At(cells.Replace("\"名前\"","read(\"x\")"),4,out start,out end)==null,"leave computed cells alone");
            string url="https://vez.invalid/abc/";
            var w=new Writing{file=file,root=root,layoutToken="abc"};
            w.text="#link(\""+url+"0\")[#image(\"sample.png\",width:100%)]\n#pagebreak()\n"+
                wrapper+"#link(\""+url+"1\")[#image(\"sample.png\",width:100%)]\n]]]\n"+
                "#place(dx: 5mm,dy: 40mm)[#link(\""+url+"2\")["+grid.Source()+"\n]]\n"+
                "#link(\""+url+"3\")[#figure(rect(width:20mm,height:5mm),kind:image,caption:[Result]) <plot>]\nSee @plot.";
            var before=File.ReadAllText(file);
            var boxes=Writing.Json.Deserialize<float[][]>(w.Execute("arrange")).OrderBy(b=>b[0]).ToArray();
            Assert(boxes.Length==4&&boxes[0][1]==0&&boxes[1][1]==1,"page and element mapping");
            Assert(Math.Abs((boxes[1][4]-boxes[1][2])*2-(boxes[0][4]-boxes[0][2]))<0.1&&
                Math.Abs(boxes[1][2]-boxes[0][2]-6*72/25.4)<0.1&&Math.Abs(boxes[1][3]-boxes[0][3]-3*72/25.4)<0.1,"move and resize in PDF");
            w.text="#panic(\"test\")";
            bool rejected=false;try{w.Execute("arrange");}catch(InvalidDataException){rejected=true;}
            Assert(rejected&&File.ReadAllText(file)==before&&Directory.GetFiles(root,".vez-layout-*").Length==0,"cleanup after error");
        }
        static void TestResearchFiles(){
            var dummy=new ToolPackage("https://example.invalid/test.zip",3,new string('0',64));
            var test=new ResearchTool("test","v-test","unused",dummy);
            var t=System.Threading.CancellationToken.None;
            bool failed=false;
            try{
                test.Install((a,path,c)=>{
                    File.WriteAllBytes(path,new byte[]{1,2,3});
                    return System.Threading.Tasks.Task.FromResult(true);
                },i=>{},"",t);
            }catch(InvalidDataException e){failed=e.Message.Contains("SHA-256");}
            Assert(failed&&!test.AnyVersion,"reject corrupt tool archive");
            failed=false;
            try{
                test.Install((a,path,c)=>{throw new IOException("offline");},i=>{},"",t);
            }catch(IOException e){failed=e.Message=="offline";}
            Assert(failed&&!Directory.EnumerateFileSystemEntries(Path.GetDirectoryName(test.Folder)).Any(),"clean partial download");
            using(var cancel=new System.Threading.CancellationTokenSource()){
                cancel.Cancel();
                try{
                    test.Install((a,path,c)=>{throw new Exception("unexpected network");},i=>{},"",cancel.Token);
                    throw new Exception("ignored cancellation");
                }catch(OperationCanceledException){}
            }
            Directory.CreateDirectory(test.Folder);
            string owned=Path.Combine(test.Folder,"test.txt"),other=Path.Combine(test.Folder,"other.typ");
            string marker=Path.Combine(test.Folder,".vez-files");
            File.WriteAllText(owned,"original",Program.Utf8);
            File.WriteAllText(other,"kept",Program.Utf8);
            File.WriteAllText(marker,"test/v-test\n"+Program.Hash("original")+" ../other.typ\n",Program.Utf8);
            try{test.Remove();throw new Exception("accepted unsafe manifest");}catch(InvalidDataException){}
            File.WriteAllText(marker,"test/v-test\n"+Program.Hash("original")+" test.txt\n",Program.Utf8);
            File.WriteAllText(owned,"changed",Program.Utf8);
            try{test.Remove();throw new Exception("removed unknown content");}catch(InvalidDataException){}
            File.WriteAllText(owned,"original",Program.Utf8);
            test.Remove();
            Assert(File.ReadAllText(other)=="kept"&&!File.Exists(owned)&&!File.Exists(marker),"remove managed files only");
        }
        static void ChemistryCases(string root){
            TestResearchFiles();
            var w=new Writing{root=root,file=Path.Combine(root,"chemical.typ"),chemistryFolder="images"};
            foreach(string alias in new[]{"エタノール","ETHANOL","ethyl alcohol","CCO"})
                Assert(new Molecule{Input=alias}.Code()=="#smiles(\"CCO\")","name resolution");
            Assert(Molecule.Parse("#mol-weight(\"酢酸\")").Code()=="#mol-weight(\"CC(=O)O\")","name in source");
            Assert(new Molecule{Input="酢酸.エタノール>>酢酸エチル.水",Type=3}.Code()==
                new Molecule{Input="CC(=O)O.CCO>>CC(=O)OCC.O",Type=3}.Code(),"reaction names");
            string salt=new Molecule{Input="塩化ナトリウム>>塩化ナトリウム",Type=3}.Code();
            Assert(Molecule.Parse(salt).Code()==salt,"multicomponent reaction round trip");
            Assert(ChemicalNames.Choices("キシレン").Length==3&&ChemicalNames.Resolve("CO")=="CO","no formula guessing");
            foreach(string name in new[]{"キシレン","propanol"}){
                try{ChemicalNames.Resolve(name);throw new Exception("Isomer auto-selected");}catch(InvalidDataException){}
            }
            foreach(string text in new[]{"#read(\"paper\")","file/dir","a\nb",new string('c',121)}){
                try{ChemicalNames.Query(text);throw new Exception("Submitted code");}catch(InvalidDataException){}
            }
            var hits=ChemicalNames.Parse(@"{""PropertyTable"":{""Properties"":[{""CID"":702,""Title"":""Ethanol"",""SMILES"":""CCO""},{""CID"":1,""Title"":""X"",""SMILES"":""#bad ""}]}}");
            Assert(hits.Length==1&&hits[0].Label.Contains("702"),"safe PubChem results");
            var inputs=new[]{@"F/C=C\F","C1CCCCC1","[Na+].[Cl-]","CC(=O)O.CCO>>CC(=O)OCC.O","CCO\r\nCC(=O)O"};
            for(int i=0;i<inputs.Length;i++){
                var m=new Molecule{Type=i,Input=inputs[i],Style=i==0?1:0,Colors=i==0,Equilibrium=i==3};
                string code=m.Code();
                Assert(Molecule.Parse(code).Code()==code,"reopen expression "+i);
                w.text="図 🧪 "+code+" 続き";w.start=w.end=w.text.IndexOf("(",StringComparison.Ordinal)+1;
                bool svg;
                var edit=Molecule.At(w,out svg);
                Assert(!svg&&edit.Code()==code&&w.Selected==code,"identify expression "+i);
                var change=Writing.Json.Deserialize<Dictionary<string,object>>(w.Edit(w.start,w.end,"#smiles(\"CCC\")","smiles"));
                Assert((string)change["chemistry"]=="smiles"&&(int)change["start"]>=Program.Utf8.GetByteCount("図 🧪 "),"UTF-8 edit");
                var image=m.Image(w,Program.Utf8.GetBytes("<svg></svg>"));
                w.text=image;w.start=w.end=3;
                Assert(Molecule.At(w,out svg).Code()==code&&svg,"recover SVG "+i);
            }
            foreach(string bad in new[]{"","CC\" ) #read(\"secret","CC\nC","CCO 2","C#C;"}){
                bool blocked=false;
                try{new Molecule{Input=bad}.Code();}catch(InvalidDataException){blocked=true;}
                Assert(blocked,"invalid expression "+bad);
            }
            Assert(Molecule.Parse("#smiles(\"CCC\", scale: 2)")==null,"don't drop custom arguments");
        }
        static void DoiCases(string dir){
            string root=Directory.CreateDirectory(Path.Combine(dir,"doi-paste")).FullName;
            var path=Path.Combine(root,"refs.bib");
            var w=new Writing{root=root,file=Path.Combine(root,"sample.typ"),bibliographyStyle="apa"};
            const string doi="https://doi.org/10.1234/EXAMPLE";
            int requests=0;
            Func<string,string> fetch=q=>{
                requests++;Assert(q=="10.1234/example","only normalized DOI sent");
                return "@article{Demo, title={Example}, doi={10.1234/example}, year=2026}";
            };
            Func<string,bool,string> paste=(source,only)=>{
                w.text=source;w.start=source.IndexOf(doi,StringComparison.Ordinal);w.end=w.start+doi.Length;
                var reply=Library.PasteDoi(w,only,fetch);
                if(reply==null)return source;
                var change=Writing.Json.Deserialize<Dictionary<string,object>>(reply);
                var bytes=Program.Utf8.GetBytes(source);
                int from=(int)change["start"],to=(int)change["end"];
                return Program.Utf8.GetString(bytes,0,from)+(string)change["text"]+Program.Utf8.GetString(bytes,to,bytes.Length-to);
            };
            Assert(paste("// "+doi,false)=="// "+doi&&requests==0,"no lookup inside comment");
            string text=paste("文献🧪 "+doi,false);
            Assert(text=="文献🧪 @Demo\n\n#bibliography(\"refs.bib\", style: \"apa\")\n","citation and style");
            string entry=paste("= 参考文献\n"+doi,true);
            Assert(entry=="= 参考文献\n#cite(<Demo>, form: none)\n#bibliography(\"refs.bib\", style: \"apa\", title: none)","no duplicate heading");
            string existing="\n#bibliography(\"refs.bib\", style: \"mla\")";
            Assert(paste(doi+existing,true)=="#cite(<Demo>, form: none)"+existing,"preserve existing bibliography");
            Assert(!paste("#set bibliography(style: \"mla\")\n"+doi,false).Contains("apa"),"document style");
            Assert(requests==1&&Library.Parse(Writing.Read(path)).Count()==1,"reuse DOI offline");
            w.dirtyFiles=new[]{path};
            bool blocked=false;
            try{paste(doi,false);}catch(Exception){blocked=true;}
            Assert(blocked&&requests==1,"dirty bibliography");
        }
        static void WritingCases(string root,string file,string pdf){
            ChemistryCases(root);
            DoiCases(root);
            var w=Writing.Json.Deserialize<Writing>(Writing.Json.Serialize(new {file,root,text="日本🧪abc",start=4,end=7,dirty=true}));
            var profile=Writing.Json.Serialize(new{result=new{tracingData=Writing.Json.Serialize(new[]{
                new{ph="B",name="compile",ts=0,tid=1},new{ph="B",name="layout",ts=60,tid=2},
                new{ph="E",name="",ts=1200,tid=1},new{ph="E",name="",ts=2100,tid=2}})}});
            var timing=Tinymist.Timings("Content-Length: "+profile.Length+"\r\n\r\n"+profile);
            Assert(timing.Contains("1.200")&&timing.Contains("2.040")&&timing.IndexOf("layout")<timing.IndexOf("compile"),"trace per thread");
            var summary=Tinymist.Summary(new Writing{text="日本🧪",start=0,end=4,encoded=Convert.ToBase64String(Program.Utf8.GetBytes("abc"))});
            Assert(summary.Contains("Selected source (including Typst markup)   3 characters")&&summary.Contains("Document text   3 characters"),"Unicode document summary");
            var jp=Tinymist.Summary(new Writing{file="part.typ",main="book.typ",japanese=true,
                text="日本語",diagnostics=new[]{1,0},elapsed=17,page=4,used=new object[]{
                    new Dictionary<string,object>{{"family","Example"},{"firstOccurLine",6},{"firstOccurFile","part.typ"},{"weight",400},{"uses",null}}
                }});
            Assert(jp.Contains("book.typ")&&jp.Contains("4 ページ")&&jp.Contains("エラー 1 件")&&jp.Contains("17 ms")&&jp.Contains("太さ 400")&&jp.Contains("part.typ の 6 行目")&&!jp.Contains("使用回数"),"localized, labeled metrics");
            using(var report=new TestReport{ReadOnly=true,Multiline=true,Text=jp}){
                report.Select(1,3);
                Assert(report.SelectWithShortcut()&&report.SelectedText==jp,"Ctrl+A in read-only summary");
            }
            var toolInput=new Writing{file=file,root=root};
            Assert(Tinymist.Profile(toolInput,"tm-profile").StartsWith("End-to-end compile including startup"),"profile saved file");
            Assert(Tinymist.Profile(toolInput,"tm-cov").Contains(Path.GetFileName(file)),"coverage saved file");
            var edit=Writing.Json.Deserialize<Dictionary<string,object>>(w.Insert("測定"));
            Assert((int)edit["start"]==10&&(int)edit["end"]==13&&(string)edit["text"]=="測定","UTF-8 replacement range");
            var emoji=new Writing{text="A🧪B"};
            var changed=Writing.Json.Deserialize<Dictionary<string,object>>(emoji.Edit(0,4,"A🧬B"));
            Assert((int)changed["start"]==1&&(int)changed["end"]==5&&(string)changed["text"]=="🧬","emoji edit");
            Assert(emoji.Edit(0,4,emoji.text)==null,"unchanged edit");
            Assert(Corrections.Suggest("#strnog[abc]",4,new string[0]).Contains("#strong[abc]"),"function correction");
            Assert(Corrections.Suggest("#strong[abc",0,new string[0]).Contains("#strong[abc]"),"delimiter");
            Assert(Corrections.Suggest("@fig-tset",2,new[]{"fig-test"}).Contains("@fig-test"),"label correction");
            Assert(Corrections.Suggest("$x + y",2,new string[0]).Contains("$x + y$"),"whole equation");
            Assert(Corrections.Suggest("$πD$",2,new string[0]).Contains("$π D$"),"Greek multiplication");
            bool rejected=false;try{Formula.Convert(@"\ce{X}");}catch(InvalidDataException){rejected=true;}
            Assert(rejected,"unknown macros");
            var grid=new GridEdit{rows=Tables.Parse("A,B,C\n\"1,2\",,3",','),caption="数値",label="tab-a",fill="EAF0FF",align="center"};
            grid.merges.Add(new[]{1,0,1,1});
            string generated=grid.Source(),body="前文\n"+generated+"\n後文";
            int a,b;
            var restored=GridEdit.At(body,body.IndexOf("#figure"),out a,out b);
            Assert(restored.Source()==generated&&body.Substring(a,b-a)==generated,"grid round trip");
            restored.rows[1][0]="42";
            string revised=body.Remove(a,b-a).Insert(a,restored.Source());
            Assert(revised.StartsWith("前文\n")&&revised.EndsWith("\n後文")&&revised.Contains("\"42\""),"table replacement");
            rejected=false;try{GridEdit.At(body.Replace("1,2","1,3"),body.IndexOf("#figure"),out a,out b);}catch(InvalidDataException){rejected=true;}
            Assert(rejected,"manual table edits");
            var sample=Path.Combine(root,"generated.typ");
            Writing.Create(sample,revised+"\n\n"+String.Join("\n\n",new[]{@"\frac{a}{b}",@"\sqrt{x^2+y^2}",@"\int_0^1 x^2 \, dx"}.Select(t=>"$ "+Formula.Convert(t)+" $")));
            Assert(File.Exists(Manuscript.Compile(sample,root,false,true)),"table and math compilation");
            TestFigures(root,sample);
            foreach(var kind in new[]{"実験レポート","卒業論文","Lab report","Report","Thesis","Slides"}){
                string draft=Path.Combine(root,kind+".typ");Writing.Create(draft,Documents.Template(kind));
                Assert(File.Exists(Manuscript.Compile(draft,root,false,true)),"template "+kind);
            }
            foreach(var kind in new[]{"png","svg"}){
                string dir=Path.Combine(root,kind);
                Documents.Pages(file,root,dir,kind);
                Assert(Directory.GetFiles(dir,"*."+kind).Length==2,"export "+kind);
            }
            var geometry=Path.Combine(root,"layout-test.typ");
            Writing.Create(geometry,"= A useful heading\n#place(top+left,dy:25pt)[First line]\n#place(top+left,dy:30pt)[Two lines overlap]\n#pagebreak()\n= Another page\nA regular paragraph.");
            string proof=Manuscript.Compile(geometry,root,false,true);
            string param=Path.Combine(root,"compiler-input.typ");
            Writing.Create(param,"#sys.inputs.at(\"project\")");
            Compilation.Current=new Compilation{inputs=new Dictionary<string,string>{{"project","A"}}};
            var firstPdf=Manuscript.Compile(param,root,false,false);
            Compilation.Current=new Compilation{inputs=new Dictionary<string,string>{{"project","B"}}};
            var secondPdf=Manuscript.Compile(param,root,false,false);
            Assert(firstPdf!=secondPdf&&File.Exists(firstPdf)&&File.Exists(secondPdf),"project inputs participate in cache key");
            Compilation.Current=null;
            var marked=Path.Combine(root,"copy-annotated.pdf");
            var owner=Guid.NewGuid().ToString("N");
            var sourceBytes=File.ReadAllBytes(proof);
            var marks=new[]{new NativePdf.Mark{page=0,from=0,to=4,note="Review 日本語"},new NativePdf.Mark{page=1,from=2,to=7,note=""}};
            NativePdf.Annotate(proof,marked,NativePdf.Stamp(proof),owner,marks,new int[0],false);
            Assert(sourceBytes.SequenceEqual(File.ReadAllBytes(proof)),"source intact");
            var snapInput=new Writing{rows=new object[]{new Dictionary<string,object>{{"data",Convert.ToBase64String(sourceBytes)},{"path","obsolete.pdf"}}}};
            var snap=Writing.Json.Deserialize<Dictionary<string,string>>(Tinymist.Snapshot(snapInput));
            Assert(File.ReadAllBytes(snap["pdf"]).SequenceEqual(sourceBytes),"preview uses in-memory bytes");
            bool blockedOutput=false;
            try{NativePdf.Annotate(proof,proof,NativePdf.Stamp(proof),owner,marks,new int[0],true);}catch(InvalidDataException){blockedOutput=true;}
            Assert(blockedOutput&&File.ReadAllBytes(proof).SequenceEqual(sourceBytes),"generated original protected");
            var old=NativePdf.Stamp(marked);
            var backup=NativePdf.Annotate(marked,marked,old,owner,marks.Take(1).ToArray(),new[]{0,1},true);
            Assert(File.Exists(backup),"recoverable direct save");
            bool stale=false;
            try{NativePdf.Annotate(marked,marked,"stale",owner,marks,new int[0],true);}catch(InvalidDataException){stale=true;}
            Assert(stale,"stale PDF protected");
            var supplied=Path.Combine(root,"insertion");
            Directory.CreateDirectory(supplied);
            var entry=Path.Combine(supplied,"entry.typ");Writing.Create(entry,"= Example");
            var inserted=Writing.Json.Deserialize<Dictionary<string,object>>(new Writing{file=geometry,root=root,text="日本語",start=2,end=2,packageDir=supplied,output=entry}.Execute("tm-insert"));
            Assert((string)inserted["text"]=="= Example"&&(int)inserted["start"]==6,"insert template at UTF-8 offset");
            Console.WriteLine("PASS annotation copy, Unicode, remove, resave, backup, conflict");
            using(var layout=new NativePdf.Book(proof)){
                Assert(layout.Outline().Any(mark=>mark.Page==2 && mark.Title=="Another page"),"PDF bookmarks");
                Assert(layout.Inspect(0).Contains("overlap")&&!layout.Inspect(1).Contains("overlap"),"layout and ordinary text");
                Assert(layout.PageWords(1)>0,"PDF counts");
            }
            using(var book=new NativePdf.Book(pdf)){
                Assert(book.Count==2&&book.Text(0).Contains("Main"),"PDF reading");
                using(var bmp=book.Page(1,500,650))Assert(bmp.Width>100&&bmp.Height>100,"presentation render");
            }
            var bib=Path.Combine(root,"refs.bib");
            var first=Library.Parse("@article{ito, title = {Test {A}}, doi={10.1234/xyz}, year=2025, file={private.pdf} }").Single();
            Assert(Library.Append(bib,first)=="ito"&&!File.ReadAllText(bib).Contains("private.pdf"),"import");
            var second=Library.Parse("@article{alias, title={Other}, doi={https://doi.org/10.1234/XYZ}}").Single();
            Assert(Library.Append(bib,second)=="ito","DOI match");
            Assert(Library.Append(bib,Library.Parse("@article{ito, title={Other}}").Single())=="ito-2","key conflict");
            Assert(Library.Parse(Writing.Read(bib)).Count()==2,"no duplicates");
            string archive=Path.Combine(root,"sources.zip");
            Documents.Archive(archive,root,new[]{sample,bib});
            using(var zip=new System.IO.Compression.ZipArchive(File.OpenRead(archive)))
                Assert(zip.Entries.Count==2&&zip.GetEntry("refs.bib")!=null,"archive");
            rejected=false;
            try{Documents.Archive(Path.Combine(root,"bad.zip"),root,new[]{Path.Combine(root,"..","outside.typ")});}catch(InvalidDataException){rejected=true;}
            Assert(rejected,"archive path");
            var comment=new Remark{quote="beta",at=0};
            Assert(comment.Locate("a beta")==2&&comment.Locate("a beta beta")<0&&comment.Locate("deleted")<0,"review target drift");
            var repeated="first value, next value";
            var anchored=new Remark{quote="value",at=6,document=Program.Hash(repeated),context=Remark.ContextAt(repeated,6,5)};
            Assert(anchored.Locate(repeated)==6&&anchored.Locate("next value")<0,"review does not switch occurrences");
            History.Save(file,"one");History.Save(file,"one");
            Assert(Directory.GetFiles(History.DirectoryFor(file)).Length==1,"deduplicate draft");
            Assert(History.Diff("x\nold","x\nnew").Contains("+ new"),"draft compare");
            w.text="[[second]] [[absent]]";w.file=Path.Combine(root,"first.md");
            Writing.Create(w.file,w.text);Writing.Create(Path.Combine(root,"second.md"),"[[first]]");
            var links=Notes.Links(w);
            Assert(links.Count==3&&links.Keys.Any(k=>k.StartsWith("Backlink")),"links and backlinks");
            Console.WriteLine("PASS citations, tables, edits, math, templates, PDF, PNG, SVG, ZIP, review, drafts and notes");
        }

        internal static void Run(string dir){
            System.Windows.Forms.Application.SetUnhandledExceptionMode(System.Windows.Forms.UnhandledExceptionMode.ThrowException);
            var root=Directory.CreateDirectory(Path.Combine(dir,"論文 テスト")).FullName;
            var chapter=Path.Combine(root,"章 1.typ");
            var file=Path.Combine(root,"main.typ");
            var image=Path.Combine(root,"sample.png");
            var rows=Tables.Parse("題名,値,\r\n\"#panic(\\) [x], 1\",\"a\"\"b\nc\",100\r\n",',');
            Assert(rows.Count==2&&rows[0].Length==3&&rows[1][1]=="a\"b\nc","Quoted CSV");
            Assert(Tables.Parse("a\t\tc\n日本語\t2\t3",'\t')[0][1]=="","TSV");
            bool invalid=false;try{Tables.Parse("\"bad",',');}catch(InvalidDataException){invalid=true;}
            Assert(invalid,"Malformed CSV");
            string table=Tables.Table(rows,true);
            using(var bitmap=new Bitmap(1600,800)){
                using(var g=Graphics.FromImage(bitmap)){g.Clear(Color.Teal);}
                bitmap.Save(image,System.Drawing.Imaging.ImageFormat.Png);
                foreach(bool jpeg in new[]{true,false}){
                    byte[] data=ImageForm.Encode(bitmap,320,jpeg,80);
                    var copy=Path.Combine(root,jpeg?"photo.jpg":"photo.png");
                    File.WriteAllBytes(copy,data);
                    Assert(Manuscript.Aspect(copy)==0.5,"Header dimensions");
                    using(var stream=new MemoryStream(data))
                    using(var scaled=Image.FromStream(stream))Assert(scaled.Width==320&&scaled.Height==160,"Image scaling");
                }
            }
            string main="= Main\n#include \"章 1.typ\"\n";
            string source="== 試料 🧪\nScientific figure\n#image(\"sample.png\", width: 60%)\n"+table+"\n#pagebreak()\nSecond page\n";
            File.WriteAllText(file,main,Program.Utf8);
            File.WriteAllText(chapter,source,Program.Utf8);
            var headings=new Manuscript(file,root,Manuscript.Purpose.Outline).Headings;
            Assert(headings.Count==2&&headings[1].FileName==chapter&&headings[1].Line==0,"Included chapter");
            var doc=new Manuscript(file,root,Manuscript.Purpose.Draft);
            Assert(doc.Headings.Count==0&&new Manuscript(file,root).Headings.Count==0,"Unneeded outline scan");
            var placeholder=doc.Rewrite(chapter,source);
            Assert(placeholder.Contains("size.width")&&!placeholder.Contains("#image("),"Image placeholder");
            string literal="// #image(\"sample.png\")\n#let v=\"image(x)\"\n";
            Assert(doc.Rewrite(chapter,literal)==literal,"Literal text");
            var diagram=doc.Rewrite(chapter,"#cetz.canvas({let p=(1,2)})\n#fletcher.diagram(node((0,0)))");
            Assert(!diagram.Contains("node(")&&!diagram.Contains("let p="),"Figure placeholders");
            var pdf=Manuscript.Compile(file,root,false,false);
            Assert(File.Exists(pdf)&&File.ReadAllBytes(pdf).Take(4).SequenceEqual(new byte[]{37,80,68,70}),"PDF");
            Assert(Manuscript.Compile(file,root,false,false)==pdf,"Cache miss");
            ButtonTests.Run(root,pdf,image);
            WritingCases(root,file,pdf);
            var exported=Path.Combine(root,"export.pdf");
            Program.ExportPdf(pdf,exported);
            Program.ExportPdf(pdf,exported);
            Assert(File.ReadAllBytes(pdf).SequenceEqual(File.ReadAllBytes(exported)),"PDF export");
            try{Program.ExportPdf(pdf,file);throw new Exception("Allowed overwrite of source");}catch(InvalidDataException){}
            var serializer=new System.Web.Script.Serialization.JavaScriptSerializer();
            var edit=serializer.Deserialize<string[]>(Manuscript.EditablePdf(file,root,false));
            var saved=new Manuscript(file,root).SourceIndex();
            Assert(edit[0]==pdf && saved.Contains(edit[1]) && saved.Contains(Path.GetFileName(chapter)),"Editable PDF source index");
            var page=Manuscript.Compile(file,root,false,false,2);
            var png=new System.Web.Script.Serialization.JavaScriptSerializer().Deserialize<object[]>(page);
            Assert((int)png[1]==2&&(int)png[2]==2&&File.Exists((string)png[0]),"Paged preview");
            using(var raster=Image.FromFile((string)png[0]))Assert(raster.Height>raster.Width,"Raster size");
            Assert(Manuscript.Compile(file,root,false,false,2)==page,"Page cache");
            Assert(Manuscript.Compile(file,root,false,false,1)!=page,"Different pages");
            var fallback=Manuscript.Compile(file,root,false,false,9);
            Assert(fallback.EndsWith(",1,2]"),"Deleted page fallback");
            var draft=Manuscript.Compile(file,root,true,false);
            Assert(File.Exists(draft)&&draft!=pdf,"Draft output");
            Assert(!Directory.GetDirectories(Program.Cache,"draft-*").Any(),"Draft cleanup");
            Assert(File.ReadAllText(file)==main&&File.ReadAllText(chapter)==source,"Original changed");
            File.AppendAllText(chapter,"\nChanged\n");
            Assert(!new Manuscript(file,root).SourceIndex().Contains(edit[1]),"Stale editable PDF");
            Assert(Manuscript.Compile(file,root,false,false)!=pdf,"Stale chapter");
            File.AppendAllText(chapter,"\n#panic(\"invalid\")\n");
            bool failed=false;try{Manuscript.Compile(file,root,false,false);}catch(InvalidDataException){failed=true;}
            Assert(failed&&File.Exists(pdf),"Retain last successful PDF");
            Console.WriteLine("PASS tables, escaping, PNG/JPEG scaling, outline, PDF, draft, cache, error retention");
        }
    }
}
