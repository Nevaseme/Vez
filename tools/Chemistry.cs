// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace TypstTools {
    // The editor and the dialog emit public Typst calls. Never execute text from the
    // manuscript (or an imported SVG) in the isolated preview.
    internal sealed class Molecule {
        internal const string Package="@preview/typed-smiles:0.14.0";
        internal static readonly string[] Functions={"smiles","mol-formula","mol-weight","reaction","molecule-grid"};
        internal static readonly string[] Styles={"default","acs","nature","rsc","wiley"};
        internal int Type,Style;
        internal bool Colors,Equilibrium;
        internal string Input="";
        internal string Function {get{return Functions[Type];}}
        internal string Imports {get{
            if(Type==3)return "reaction, mol, rxn-arrow";
            if(Type==4)return "molecule-grid, mol, mol-formula, mol-weight";
            return Function;
        }}
        string Options {
            get{return (Style==0?"":", style: "+Program.Literal(Styles[Style]))+(Colors?", color: true":"");}
        }
        internal static bool Valid(string m){
            return !String.IsNullOrEmpty(m)&&m.Length<=256&&Regex.IsMatch(m,@"\A[A-Za-z0-9@+\-=/\\#:.%\[\]()*$~]+\z");
        }
        static string Literal(string input){
            string m=ChemicalNames.Resolve(input);
            Program.Check(Valid(m),"Enter one name or SMILES per molecule (1–256 characters).");
            return Program.Literal(m);
        }
        static string Side(string side){
            // Keep salts consistent with the equivalent reaction SMILES.
            var parts=side.Split('.').SelectMany(p=>ChemicalNames.Resolve(p).Split('.')).ToArray();
            Program.Check(parts.Length<=8,"Use up to eight molecules per side.");
            return String.Join(", [+], ",parts.Select(p=>"mol("+Literal(p)+")"));
        }
        internal string Code(){
            switch(Type){
                case 0:return "#smiles("+Literal(Input)+Options+")";
                case 1:case 2:return "#"+Function+"("+Literal(Input)+")";
                case 3:
                    var pair=Input.Split(new[]{">>"},StringSplitOptions.None);
                    Program.Check(pair.Length==2,"Use reactants>>products, e.g. CCO>>CC=O");
                    return "#reaction("+Side(pair[0])+", rxn-arrow("+(Equilibrium?"kind: \"equilibrium\"":"")+"), "+Side(pair[1])+")";
                default:
                    var rows=Input.Split(new[]{'\r','\n'},StringSplitOptions.RemoveEmptyEntries);
                    Program.Check(rows.Length>=2&&rows.Length<=12,"Enter 2–12 SMILES, one per line.");
                    return "#molecule-grid(columns: 2, ..("+String.Join(", ",rows.Select(Literal))+
                        ").map(s => mol(s, label: [#mol-formula(s) · #calc.round(mol-weight(s), digits: 2) g/mol])))";
            }
        }
        internal string Document(){
            return "#import \""+Package+"\": "+Imports+"\n#set page(width: auto, height: auto, margin: 4pt, fill: none)\n"+Code()+"\n";
        }

        // Accept only expressions which can be losslessly round-tripped. Extra
        // rendering arguments and custom code must remain under the author's control.
        internal static Molecule Parse(string code){
            var m=new Molecule();
            m.Type=Array.FindIndex(Functions,f=>code.StartsWith("#"+f+"(",StringComparison.Ordinal));
            if(m.Type<0||code.Length>8192)return null;
            Func<string,string[]> strings=s=>Regex.Matches(s,@"""([^""]*)""").Cast<Match>()
                .Select(v=>v.Groups[1].Value.Replace("\\\\","\\")).ToArray();
            var values=strings(code);
            if(values.Length==0)return null;
            if(m.Type==3){
                string arrow=code.Contains("kind: \"equilibrium\"")?"rxn-arrow(kind: \"equilibrium\")":"rxn-arrow()";
                var pair=code.Split(new[]{arrow},StringSplitOptions.None);
                if(pair.Length!=2)return null;
                m.Equilibrium=arrow!="rxn-arrow()";
                m.Input=String.Join(".",strings(pair[0]))+">>"+String.Join(".",strings(pair[1]));
            }else if(m.Type==4)m.Input=String.Join("\r\n",values);
            else{
                m.Input=values[0];
                m.Colors=code.Contains("color: true");
                m.Style=Array.FindIndex(Styles,s=>code.Contains("style: \""+s+"\""));
                if(m.Style<0)m.Style=0;
            }
            if(m.Type<=2&&code=="#"+m.Function+"("+Program.Literal(m.Input)+")"&&
               (ChemicalNames.Choices(m.Input)!=null||ChemicalNames.Resolve(m.Input)!=m.Input))return m;
            try{return m.Code()==code?m:null;}catch(InvalidDataException){return null;}
        }
        const string Tag="<!-- Vez SMILES ";
        internal string Image(Writing w,byte[] bytes){
            string svg=Program.Utf8.GetString(bytes);
            Program.Check(svg.Contains("<svg")&&svg.Contains("</svg>"),"No structure was rendered.");
            string content=svg+"\n"+Tag+Convert.ToBase64String(Program.Utf8.GetBytes(Code()))+" -->\n";
            return SaveFigure(w,"structure",content);
        }
        internal static string SaveFigure(Writing w,string prefix,string content){
            var dir=w.chemistryAtRoot?w.root:w.Dir;
            foreach(string item in (w.chemistryFolder??"").Split('/')){
                if(item.Length==0)continue;
                Program.Check(item!="."&&item!=".."&&!item.EndsWith(".")&&item.IndexOfAny(Path.GetInvalidFileNameChars())<0,
                    "Invalid figure folder.");
                dir=Path.Combine(dir,item);
                Program.CheckPath(w.root,dir);
                Directory.CreateDirectory(dir);
                Program.CheckPath(w.root,dir);
            }
            string file=Path.Combine(dir,prefix+"-"+Program.Hash(content).Substring(0,20)+".svg");
            Program.CheckPath(w.root,file);
            if(File.Exists(file))Program.Check(!w.IsDirty(file)&&Writing.Read(file,16777216)==content,"Image already exists with different content.");
            else Writing.Create(file,content);
            return "#image("+Program.Literal(w.Relative(file))+")";
        }
        static Molecule ImageSource(Writing w,string call){
            var match=Regex.Match(call,@"^#image\(""([^""]*structure-[0-9a-f]{20}\.svg)""\)$");
            if(!match.Success)return null;
            string file=w.Resolve(w.Dir,match.Groups[1].Value);
            if(!File.Exists(file)||w.IsDirty(file))return null;
            string svg=Writing.Read(file,16777216);
            int at=svg.LastIndexOf(Tag,StringComparison.Ordinal);
            if(at<0||!svg.EndsWith(" -->\n")||Path.GetFileName(file)!="structure-"+Program.Hash(svg).Substring(0,20)+".svg")return null;
            string raw=svg.Substring(at+Tag.Length,svg.Length-at-Tag.Length-5);
            if(raw.Length>16384)return null;
            try{return Parse(Program.Utf8.GetString(Convert.FromBase64String(raw)));}catch(FormatException){return null;}
        }
        internal static Molecule At(Writing w,out bool image){
            image=false;
            if(w.inputs!=null&&w.inputs.mode=="rdkit"){
                return new Molecule{Input=w.inputs.data,Colors=w.inputs.option=="color"};
            }
            // Inspect one bounded line. Ignore parentheses inside SMILES strings.
            int a=w.start,b=w.end;
            while(a>0&&w.text[a-1]!='\n'&&w.start-a<8192)a--;
            while(b<w.text.Length&&w.text[b]!='\n'&&b-w.end<8192)b++;
            Program.Check(b-a<=24576,"Select a single structure.");
            string line=w.text.Substring(a,b-a);
            foreach(Match head in Regex.Matches(line,@"#(smiles|mol-weight|mol-formula|reaction|molecule-grid|image)\(")){
                int begin=a+head.Index;
                if(begin>w.start)break;
                int depth=1,i=begin+head.Length;
                bool quoted=false;
                for(;i<b&&depth>0;i++){
                    char c=w.text[i];
                    if(quoted&&c=='\\'){i++;continue;}
                    if(c=='"')quoted=!quoted;
                    if(quoted)continue;
                    if(c=='(')depth++;
                    if(c==')')depth--;
                }
                if(i<w.end)continue;
                Program.Check(depth==0,"Edit incomplete or multiline calls in the source.");
                string call=w.text.Substring(begin,i-begin);
                image=head.Groups[1].Value=="image";
                var model=image?ImageSource(w,call):Parse(call);
                if(model==null&&i==w.start){image=false;continue;}
                Program.Check(model!=null,"This expression has custom options. Edit it directly in the source.");
                w.start=begin;w.end=i;
                return model;
            }
            string text=w.Selected.Trim();
            return new Molecule{Input=text,Type=text.Contains(">>")?3:text.Contains("\n")?4:0};
        }
        internal static string Run(Writing w){
            bool svg;
            var initial=At(w,out svg);
            using(var f=w.feature=="rdkit"?(ToolForm)new RdkitForm(w,initial):new ChemistryForm(w,initial,svg)){
                bool enabled=w.rdkit;
                string result=f.ShowDialog()==DialogResult.OK?f.Result:null;
                if(enabled==w.rdkit)return result;
                var reply=String.IsNullOrEmpty(result)?new Dictionary<string,object>():Writing.Json.Deserialize<Dictionary<string,object>>(result);
                reply["rdkit"]=w.rdkit;
                return Writing.Json.Serialize(reply);
            }
        }

        internal byte[] Render(string format,CancellationToken cancel){
            string source=Document();
            cancel.ThrowIfCancellationRequested();
            string dir=Path.Combine(Path.GetTempPath(),"vez-chem-"+Guid.NewGuid().ToString("N"));
            string path=Path.Combine(dir,"diagram.typ"),dest=Path.Combine(dir,"diagram."+format);
            Directory.CreateDirectory(dir);
            try{
                File.WriteAllText(path,source,Program.Utf8);
                var args="compile --root "+Program.QuoteArg(dir)+" diagram.typ diagram."+format;
                using(var child=Process.Start(new ProcessStartInfo(Manuscript.Runtime,args){
                    WorkingDirectory=dir,UseShellExecute=false,CreateNoWindow=true,
                    RedirectStandardOutput=true,RedirectStandardError=true})){
                    var error=child.StandardError.ReadToEndAsync();
                    child.BeginOutputReadLine();
                    using(cancel.Register(()=>{try{if(!child.HasExited)child.Kill();}catch(InvalidOperationException){}catch(System.ComponentModel.Win32Exception){}})){
                        if(!child.WaitForExit(30000)){
                            child.Kill();child.WaitForExit();throw new TimeoutException("Drawing took too long.");
                        }
                        cancel.ThrowIfCancellationRequested();
                        string reason=error.Result.Split('\n').FirstOrDefault(l=>l.Contains("error:"));
                        Program.Check(child.ExitCode==0,reason??"Check the SMILES or package connection.");
                    }
                }
                Program.Check(File.Exists(dest)&&new FileInfo(dest).Length<=16777216,"Diagram too large.");
                return File.ReadAllBytes(dest);
            }finally{
                if(File.Exists(dest))File.Delete(dest);
                if(File.Exists(path))File.Delete(path);
                Directory.Delete(dir);
            }
        }
    }

    internal sealed class ChemistryForm:ToolForm {
        // The control tests supply an in-memory image so they also work offline.
        internal Func<Molecule,string,CancellationToken,byte[]> Render=(m,f,c)=>m.Render(f,c);
        readonly Writing w;
        readonly bool ja;
        internal readonly TextBox Input=new TextBox{Dock=DockStyle.Fill,Multiline=true,ScrollBars=ScrollBars.Vertical,MaxLength=4096};
        internal readonly ComboBox Kind=Choice(196),Style=Choice(110);
        readonly CheckBox colors=new CheckBox{AutoSize=true,Margin=new Padding(10,9,0,0)};
        readonly CheckBox equilibrium=new CheckBox{AutoSize=true,Margin=new Padding(10,9,0,0)};
        internal readonly CheckBox Svg=new CheckBox{AutoSize=true,Margin=new Padding(8,10,6,0)};
        readonly Label hint=new Label{AutoSize=true,Padding=new Padding(0,6,0,6)};
        readonly PictureBox diagram=new PictureBox{Dock=DockStyle.Fill,BackColor=Color.White,SizeMode=PictureBoxSizeMode.Zoom,BorderStyle=BorderStyle.FixedSingle};
        readonly TextBox code=new TextBox{ReadOnly=true,Dock=DockStyle.Fill,Multiline=true,ScrollBars=ScrollBars.Vertical,BackColor=Color.White};
        readonly Button apply,lookup;
        internal Func<string,CancellationToken,Task<ChemicalNames.Hit[]>> Search=ChemicalNames.Search;
        CancellationTokenSource searching;
        readonly System.Windows.Forms.Timer debounce=new System.Windows.Forms.Timer{Interval=280};
        CancellationTokenSource active;
        Task<byte[]> pending;
        string ready;
        static ComboBox Choice(int width){return new ComboBox{DropDownStyle=ComboBoxStyle.DropDownList,Width=width};}
        string T(string en,string jp){return ja?jp:en;}
        internal ChemistryForm(Writing source,Molecule initial,bool svg):base(source.japanese?"化学構造式":"Chemistry"){
            w=source;ja=w.japanese;
            MinimumSize=new Size(610,460);
            ClientSize=new Size(745,510);
            Kind.Items.AddRange(ja?new[]{"構造式","分子式","モル質量 (g/mol)","反応図","分子一覧"}:
                new[]{"Structure","Molecular formula","Molar mass (g/mol)","Reaction","Molecule grid"});
            Style.Items.AddRange(new[]{T("Default","標準"),"ACS","Nature","RSC","Wiley"});
            Kind.SelectedIndex=initial.Type;
            Style.SelectedIndex=initial.Style;
            colors.Text=T("Atom colors","原子を色分け");colors.Checked=initial.Colors;
            equilibrium.Text=T("Equilibrium","平衡矢印");equilibrium.Checked=initial.Equilibrium;
            Svg.Text=T("Save as SVG","SVG として保存");Svg.Checked=svg;
            Input.Text=initial.Input;
            Input.AccessibleName=T("Name or SMILES","物質名または SMILES");Style.AccessibleName=T("Style","書式");Kind.AccessibleName=T("Output","出力");
            code.AccessibleName=T("Typst source","Typst コード");
            TopBar.Controls.AddRange(new Control[]{Kind,Style,colors,equilibrium});
            var layout=new TableLayoutPanel{Dock=DockStyle.Fill,RowCount=4,ColumnCount=1};
            layout.ColumnStyles.Add(new ColumnStyle(SizeType.Percent,100));
            layout.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            layout.RowStyles.Add(new RowStyle(SizeType.Absolute,74));
            layout.RowStyles.Add(new RowStyle(SizeType.Percent,100));
            layout.RowStyles.Add(new RowStyle(SizeType.Absolute,64));
            layout.Controls.Add(hint,0,0);layout.Controls.Add(Input,0,1);
            layout.Controls.Add(diagram,0,2);layout.Controls.Add(code,0,3);
            Body.Controls.Add(layout);
            ((Button)CancelButton).Text=T("Cancel","キャンセル");
            apply=Add(Footer,w.start==w.end?T("Insert","挿入"):T("Replace","置換"),Accept,true);
            apply.Enabled=false;
            Footer.Controls.Add(Svg);
            Add(Footer,"RDKit…",Advanced);
            lookup=Add(Footer,"PubChem…",Lookup);
            AcceptButton=apply;
            foreach(var field in new[]{Kind,Style})field.SelectedIndexChanged+=(s,e)=>Changed();
            foreach(var field in new[]{colors,equilibrium,Svg})field.CheckedChanged+=(s,e)=>Changed();
            Input.TextChanged+=(s,e)=>Changed();
            debounce.Tick+=(s,e)=>{debounce.Stop();Draw(false);};
            Shown+=(s,e)=>{Changed();Input.Focus();Input.SelectAll();};
            FormClosing+=(s,e)=>{
                if(searching!=null)searching.Cancel();
                Stop();
                // Wait only for the cancelled background process to release its temporary files.
                if(pending!=null&&!pending.IsCompleted)try{pending.Wait(1500);}catch(AggregateException){}
            };
        }
        void Stop(){
            debounce.Stop();
            if(active!=null)active.Cancel();
        }
        protected override void Dispose(bool disposing){
            if(disposing){Stop();debounce.Dispose();if(diagram.Image!=null){diagram.Image.Dispose();diagram.Image=null;}}
            base.Dispose(disposing);
        }
        Molecule Value(){
            return new Molecule{Type=Kind.SelectedIndex,Input=Input.Text.Trim(),Style=Style.SelectedIndex,Colors=colors.Checked,Equilibrium=equilibrium.Checked};
        }
        void Advanced(){
            Stop();
            using(var f=new RdkitForm(w,Value())){
                if(f.ShowDialog()==DialogResult.OK){Done(f.Result);return;}
            }
            if(ready==null)Changed();
        }
        async void Lookup(){
            string query=Input.Text.Trim();
            var choices=ChemicalNames.Choices(query);
            if(choices!=null){
                var name=Writing.Pick(T("Select an isomer","異性体を選択"),choices,ja);
                if(name!=null)Input.Text=name;
                return;
            }
            query=ChemicalNames.SearchName(query);
            try{ChemicalNames.Query(query);}catch(InvalidDataException ex){Status.Text=ex.Message;return;}
            if(MessageBox.Show(this,T("Send this name to PubChem (NCBI)?","この名前を PubChem (NCBI) に送信しますか？")+
                "\n\n"+query,Text,MessageBoxButtons.OKCancel,MessageBoxIcon.Question)!=DialogResult.OK)return;
            Stop();
            lookup.Enabled=false;
            Status.Text=T("Searching PubChem…","PubChem を検索しています…");
            using(var job=new CancellationTokenSource()){
                searching=job;
                try{
                    var hits=await Search(query,job.Token);
                    if(job.IsCancellationRequested||IsDisposed)return;
                    if(hits.Length==0){
                        Status.Text=T("No match. Try an English name or enter SMILES.","該当なし。英語名か SMILES をお試しください。");
                        return;
                    }
                    var label=Writing.Pick(T("PubChem — confirm the compound","PubChem — 物質を確認"),hits.Select(h=>h.Label),ja);
                    if(label!=null)Input.Text=hits.First(h=>h.Label==label).SMILES;
                    else Changed();
                }catch(Exception){
                    if(!job.IsCancellationRequested&&!IsDisposed)Status.Text=T("PubChem unavailable. Local names and SMILES still work.","PubChem に接続できません。内蔵の名前と SMILES は使えます。");
                }finally{
                    searching=null;
                    if(!IsDisposed)lookup.Enabled=true;
                }
            }
        }
        void Changed(){
            if(searching!=null)searching.Cancel();
            Stop();
            Style.Visible=colors.Visible=Kind.SelectedIndex==0;
            lookup.Visible=Kind.SelectedIndex<=2;
            lookup.Text=ChemicalNames.Choices(Input.Text)==null?"PubChem…":T("Isomer…","異性体…");
            equilibrium.Visible=Kind.SelectedIndex==3;
            hint.Text=Kind.SelectedIndex==3?T("Reaction SMILES   CCO>>CC=O","反応 SMILES   CCO>>CC=O"):
                Kind.SelectedIndex==4?T("Names or SMILES   One per line (2–12)","物質名または SMILES   1 行に 1 分子（2～12 分子）"):
                T("Name or SMILES   e.g. ethanol or CCO","物質名または SMILES   例　エタノール、ethanol、CCO");
            if(diagram.Image!=null){diagram.Image.Dispose();diagram.Image=null;}
            ready=null;apply.Enabled=false;
            code.Clear();Status.Text="";
            if(Input.Text.Trim().Length==0)return;
            try{
                code.Text=Value().Code();
                Status.Text=Svg.Checked?T("The SVG will be saved with your figures.","指定の画像フォルダーに SVG を保存します。"):
                    T("The first drawing downloads the Typst package.","初回のみ Typst パッケージを取得します。");
                debounce.Start();
            }catch(InvalidDataException ex){
                Status.Text=ja?(ChemicalNames.Choices(Input.Text)!=null?"「異性体」から構造を選択してください。":
                    "名前または SMILES を確認してください。辞書にない物質は英語名で PubChem を検索できます。"):ex.Message;
            }
        }
        void Accept(){
            var value=Value();
            if(ready==null||ready!=value.Code())return;
            if(Svg.Checked)Draw(true);
            else Finish(value,value.Code());
        }
        void Finish(Molecule value,string source){
            var result=w.Edit(w.start,w.end,source,Svg.Checked?null:value.Function);
            if(result==null){Close();return;}
            Done(result);
        }
        async void Draw(bool save){
            if(pending!=null&&!pending.IsCompleted){debounce.Start();return;}
            var value=Value();
            apply.Enabled=false;
            Status.Text=T("Drawing…","描画中…");
            using(var job=new CancellationTokenSource()){
                active=job;
                try{
                    var bytes=await (pending=Task.Run(()=>Render(value,save?"svg":"png",job.Token)));
                    if(job.IsCancellationRequested||IsDisposed)return;
                    if(save){Finish(value,value.Image(w,bytes));return;}
                    using(var stream=new MemoryStream(bytes))
                    using(var decoded=System.Drawing.Image.FromStream(stream)){
                        Program.Check((long)decoded.Width*decoded.Height<=16*1024*1024,"Diagram too large.");
                        diagram.Image=new Bitmap(decoded);
                    }
                    ready=value.Code();apply.Enabled=true;
                    Status.Text=Svg.Checked?T("Insert an SVG file. Reopen it here to edit.","SVG を挿入します。後からこの画面で再編集できます。"):
                        T("Insert editable Typst code.","編集可能な Typst コードを挿入します。");
                }catch(Exception e){
                    if(!job.IsCancellationRequested&&!IsDisposed){
                        Status.Text=e.GetBaseException().Message;
                        apply.Enabled=save;
                    }
                }finally{if(active==job)active=null;}
            }
        }
    }
}
