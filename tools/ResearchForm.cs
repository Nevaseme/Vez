// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace TypstTools {
    internal sealed class ResearchForm:ToolForm {
        readonly Writing w;
        readonly bool ja;
        readonly Dictionary<string,bool> changes=new Dictionary<string,bool>();
        internal readonly ComboBox Tool=Combo(193),ActionBox=Combo(165);
        readonly CheckBox enabled=new CheckBox{AutoSize=true,Margin=new Padding(10,9,8,0)};
        readonly CheckBox keep=new CheckBox{AutoSize=true,Margin=new Padding(8,9,0,0)};
        readonly TextBox sigma=new TextBox{Width=80};
        ResearchKit.Request computed;
        readonly TextBox source=Area(false),summary=Area(true);
        readonly TextBox x=new TextBox{Width=75},y=new TextBox{Width=90},sheet=new TextBox{Width=125};
        readonly TextBox xlabel=new TextBox{Width=135},ylabel=new TextBox{Width=135},option=new TextBox{Width=155};
        readonly Label hint=new Label{Dock=DockStyle.Top,Height=64,AutoEllipsis=true};
        readonly FlowLayoutPanel fields=new FlowLayoutPanel{Dock=DockStyle.Top,AutoSize=true,Padding=new Padding(0,4,0,8)};
        readonly PictureBox picture=new PictureBox{Dock=DockStyle.Fill,BackColor=Color.White,SizeMode=PictureBoxSizeMode.Zoom};
        readonly Button add,remove,open,clear,go,insert,table;
        ResearchKit.Result result;
        CancellationTokenSource active;
        bool closing,settingUp;
        string ext="",binary;
        internal Func<ResearchKit,bool> Installed=k=>k.Installed,Present=k=>k.AnyVersion;
        internal Action<ResearchKit,Action<string>,CancellationToken> Install=(k,p,c)=>k.Install(p,c);
        internal Action<ResearchKit> Uninstall=k=>k.Remove();
        internal Func<ResearchKit,ResearchKit.Request,CancellationToken,ResearchKit.Result> Execute=(k,r,c)=>k.Calculate(r,c);
        ResearchKit Kit {get{return ResearchKit.All[Tool.SelectedIndex];}}
        string Operation {get{return Kit.Modes[ActionBox.SelectedIndex];}}
        string T(string en,string jp){return ja?jp:en;}
        static ComboBox Combo(int width){return new ComboBox{DropDownStyle=ComboBoxStyle.DropDownList,Width=width};}
        static TextBox Area(bool read){
            return new TextBox{Multiline=true,ReadOnly=read,Dock=DockStyle.Fill,ScrollBars=ScrollBars.Both,
                MaxLength=2000000,WordWrap=false,BackColor=Color.White,AcceptsReturn=true};
        }
        static string[] Names(bool jp,int i){
            string[] en={"Line|Scatter|Line + markers|Bars","Linear|Quadratic|Cubic|Exponential|Gaussian",
                "Differentiate|Integrate|Solve over reals|Simplify|Expand|Factor","Mermaid|Graphviz DOT",
                "Unit cell|Powder XRD","IR|Raman|NMR"};
            string[] ja={"折れ線|散布図|線と点|棒グラフ","直線|二次|三次|指数|ガウス",
                "微分|積分|方程式（実数解）|簡約|展開|因数分解","Mermaid|Graphviz DOT",
                "単位格子|粉末 XRD","赤外 (IR)|ラマン|NMR"};
            return (jp?ja[i]:en[i]).Split('|');
        }
        internal static string Run(Writing w){
            using(var f=new ResearchForm(w)){
                var edit=f.ShowDialog()==DialogResult.OK?f.Result:null;
                if(f.changes.Count==0)return edit;
                var reply=String.IsNullOrEmpty(edit)?new Dictionary<string,object>():Writing.Json.Deserialize<Dictionary<string,object>>(edit);
                reply["research"]=f.changes;
                return Writing.Json.Serialize(reply);
            }
        }
        internal ResearchForm(Writing writing):base(writing.japanese?"研究ツール":"Research tools"){
            w=writing;ja=w.japanese;
            MinimumSize=new Size(805,545);ClientSize=new Size(1010,655);
            Tool.Items.AddRange(ja?new[]{"学術グラフ","回帰分析・曲線近似","数式計算","模式図","結晶構造・XRD","スペクトル"}:
                new[]{"Scientific plots","Curve fitting","Symbolic math","Diagrams","Crystals and XRD","Spectra"});
            Tool.AccessibleName=T("Tool","分野");ActionBox.AccessibleName=T("Operation","操作");
            enabled.Text=T("Enabled","有効");
            TopBar.Controls.AddRange(new Control[]{Tool,ActionBox,enabled});
            add=Add(TopBar,T("Install…","追加…"),()=>Manage(true));
            remove=Add(TopBar,T("Remove files…","ファイルを削除…"),()=>Manage(false));
            var layout=new TableLayoutPanel{Dock=DockStyle.Fill,ColumnCount=2,RowCount=1};
            layout.ColumnStyles.Add(new ColumnStyle(SizeType.Percent,43));
            layout.ColumnStyles.Add(new ColumnStyle(SizeType.Percent,57));
            var left=new Panel{Dock=DockStyle.Fill};
            var right=new Panel{Dock=DockStyle.Fill};
            source.AccessibleName=T("Data or expression","データ・式");
            source.Font=new Font("Consolas",10);
            summary.AccessibleName=T("Result","結果");
            summary.Dock=DockStyle.Bottom;summary.Height=130;
            keep.Text=T("Include input as source comments","入力を原稿のコメントに残す");
            keep.Dock=DockStyle.Bottom;
            keep.Visible=w.keepInputs;
            left.Controls.Add(source);left.Controls.Add(hint);left.Controls.Add(keep);
            right.Controls.Add(picture);right.Controls.Add(summary);
            layout.Controls.Add(left,0,0);layout.Controls.Add(right,1,0);
            Body.Controls.Add(layout);Body.Controls.Add(fields);
            ((Button)CancelButton).Text=T("Close","閉じる");
            go=Add(Footer,T("Run","実行"),Calculate,true);
            insert=Add(Footer,T("Insert figure","図を挿入"),()=>Save(false));
            table=Add(Footer,T("Insert table","表を挿入"),()=>Save(true));
            open=Add(Footer,T("Open file…","ファイルを開く…"),OpenData);
            clear=Add(Footer,T("Clear","クリア"),ClearInput);
            foreach(var field in new[]{source,x,y,sigma,xlabel,ylabel,option,sheet}){
                field.TextChanged+=(s,e)=>{if(!settingUp)ResetResult();};
            }
            Tool.SelectedIndexChanged+=(s,e)=>ChangeTool();
            ActionBox.SelectedIndexChanged+=(s,e)=>{if(!settingUp)Configure();};
            enabled.CheckedChanged+=(s,e)=>{
                if(settingUp)return;
                SetEnabled(enabled.Checked);
                ResetResult();
            };
            string text=w.inputs==null?w.Selected.Trim():w.inputs.data;
            settingUp=true;source.Text=WindowsLines(text);settingUp=false;
            if(w.inputs==null){
                int selected=String.IsNullOrEmpty(w.feature)?Detect(text):Array.FindIndex(ResearchKit.All,k=>k.Id==w.feature);
                Program.Check(selected>=0,"Unknown research tool.");
                Tool.SelectedIndex=selected;
                if(Kit.Id=="diagrams"&&(text.StartsWith("digraph")||text.StartsWith("graph {")))ActionBox.SelectedIndex=1;
                if(Tool.SelectedIndex==2&&text.Contains("="))ActionBox.SelectedIndex=2;
            }else{
                var r=w.inputs;
                var kit=ResearchKit.All.SingleOrDefault(k=>k.Modes.Contains(r.mode));
                Program.Check(kit!=null,"Unknown research operation.");
                Tool.SelectedIndex=Array.IndexOf(ResearchKit.All,kit);
                ActionBox.SelectedIndex=Array.IndexOf(kit.Modes,r.mode);
                x.Text=r.x;y.Text=r.y;sigma.Text=r.sigma;sheet.Text=r.sheet;
                xlabel.Text=r.xlabel;ylabel.Text=r.ylabel;option.Text=r.option;
                keep.Checked=true;
            }
            Shown+=(s,e)=>{RefreshKit();source.Focus();};
            FormClosing+=(s,e)=>{
                if(active==null)return;
                e.Cancel=true;closing=true;active.Cancel();
                Status.Text=T("Stopping…","中止しています…");
            };
        }
        static string WindowsLines(string text){
            return text.Replace("\r\n","\n").Replace('\r','\n').Replace("\n","\r\n");
        }
        static int Detect(string text){
            if(text.StartsWith("data_"))return 4;
            if(text.StartsWith("##"))return 5;
            if(new[]{"flowchart ","graph ","digraph","sequenceDiagram","classDiagram","stateDiagram"}.Any(p=>text.StartsWith(p)))return 3;
            if(text.Length>0&&!text.Contains("\n"))return 2;
            return 0;
        }
        bool Original(){
            bool on;
            return w.research!=null&&w.research.TryGetValue(Kit.Id,out on)&&on;
        }
        void SetEnabled(bool on){
            if(Original()==on)changes.Remove(Kit.Id);
            else changes[Kit.Id]=on;
        }
        void ChangeTool(){
            settingUp=true;
            bool changed;
            enabled.Checked=changes.TryGetValue(Kit.Id,out changed)?changed:Original();
            ActionBox.Items.Clear();ActionBox.Items.AddRange(Names(ja,Tool.SelectedIndex));ActionBox.SelectedIndex=0;
            if(Tool.SelectedIndex>1&&binary!=null){source.Text="";source.ReadOnly=false;ext="";binary=null;}
            if(Tool.SelectedIndex==2){x.Clear();variableMode=true;option.Clear();}
            if(Tool.SelectedIndex<2&&variableMode){x.Clear();variableMode=false;}
            settingUp=false;Configure(true);
        }
        void Field(string name,TextBox box){
            box.AccessibleName=name;fields.Controls.Add(Caption(name));fields.Controls.Add(box);
        }
        void Configure(bool toolChanged=false){
            foreach(var label in fields.Controls.OfType<Label>().ToList())label.Dispose();
            fields.Controls.Clear();
            var id=Kit.Id;
            open.Visible=id!="algebra";
            insert.Text=id=="algebra"?T("Insert math","数式を挿入"):T("Insert figure","図を挿入");
            table.Visible=id=="regression"||Operation=="xrd";
            summary.Dock=id=="algebra"?DockStyle.Fill:DockStyle.Bottom;
            picture.Visible=id!="algebra";
            if(id=="plots"||id=="regression"){
                Field(T("Sheet / matrix","シート・行列"),sheet);
                Field(T("X column","X 列"),x);Field(T("Y column","Y 列"),y);
                hint.Text=T("Paste rows or open a CSV, Excel or MAT file. Columns default to 1 and 2. Use a header or a number.",
                    "表を貼り付けるか CSV・Excel・MAT を開きます。列は見出し名か列番号で指定します。既定は 1 列目と 2 列目です。");
                if(id=="regression"){
                    Field(T("Y std. dev. column","Y の標準偏差列"),sigma);
                    hint.Text+=T(" Optional: a column of positive Y standard deviations."," 任意で Y の標準偏差（正の値）の列を指定します。");
                }
                if(id=="plots")hint.Text+=T(" For several Y columns use 2,3."," Y 列は 2,3 のように複数指定できます。");
            }else if(id=="algebra"){
                Field(T("Variable (x)","変数 (x)"),x);
                if(Operation=="integrate")Field(T("Bounds (0,1)","積分区間 (0,1)"),option);
                hint.Text=T("Use * for multiplication and ^ for powers. Try sin(x)*x^2 or, for Solve, x^2 = 4.",
                    "掛け算は *、累乗は ^ を使います。例　sin(x)*x^2、方程式なら x^2 = 4");
            }else if(id=="diagrams"){
                hint.Text=Operation=="dot"?"digraph G { A -> B; B -> C; }":"flowchart LR\n  A --> B --> C";
            }else if(id=="crystals"){
                option.Clear();
                Field(Operation=="cell"?T("View (3D / ab / ac / bc)","投影 (3D / ab / ac / bc)"):
                    T("Wavelength (1.5406 Å)","波長 (1.5406 Å)"),option);
                hint.Text=T("Open or paste one CIF with fractional coordinates and space group. XRD shows theoretical peaks.",
                    "空間群と分率座標がある CIF を 1 件開くか貼り付けます。粉末 XRD は理論ピークです。");
            }else hint.Text=T("Open a JCAMP-DX spectrum or paste X and Y columns. IR and NMR run from high to low.",
                    "JCAMP-DX を開くか、横軸と強度の 2 列を貼り付けます。IR と NMR は横軸を降順にします。");
            if(id=="plots"||id=="regression"||id=="spectra"){
                Field(T("X label","横軸名"),xlabel);Field(T("Y label","縦軸名"),ylabel);
            }
            // Shown checks the initial tool. Operations within a tool share its installation.
            if(toolChanged&&Visible)RefreshKit();
            else ResetResult();
        }
        bool variableMode,ready;
        string missing;
        void RefreshKit(){
            ready=Installed(Kit);
            bool files=ready||Present(Kit);
            missing=ready?"":Kit.Size(ja)+"\r\n"+Kit.Contents;
            add.Visible=!ready;
            add.Text=files&&!ready?T("Update…","更新…"):T("Install…","追加…");
            remove.Visible=files;
            ResetResult();
        }
        void ClearImage(){
            if(picture.Image!=null){picture.Image.Dispose();picture.Image=null;}
        }
        protected override void Dispose(bool disposing){
            if(disposing){
                ClearImage();
                foreach(var box in new[]{sheet,x,y,sigma,xlabel,ylabel,option})box.Dispose();
            }
            base.Dispose(disposing);
        }
        void ResetResult(){
            result=null;computed=null;ClearImage();
            keep.Enabled=binary==null;
            if(binary!=null)keep.Checked=false;
            summary.Text=missing;
            Status.Text=!ready?T("Install this tool to run it locally.","「追加」でこの機能を導入できます。"):
                enabled.Checked?T("Ready","実行できます。"):T("Enable this tool to use the installed files.","「有効」をオンにすると使えます。");
            Buttons();
        }
        void Buttons(){
            bool idle=active==null;
            TopBar.Enabled=Body.Enabled=open.Enabled=clear.Enabled=idle;
            go.Enabled=idle&&ready&&enabled.Checked&&source.TextLength>0;
            insert.Enabled=idle&&result!=null&&(result.svg!=null||result.math!=null);
            table.Enabled=idle&&result!=null&&result.rows!=null;
        }
        void ClearInput(){
            binary=null;ext="";source.ReadOnly=false;source.Clear();source.Focus();
        }
        void OpenData(){
            string filter=Kit.Id=="crystals"?"CIF|*.cif":
                Kit.Id=="diagrams"?"Mermaid, DOT|*.mmd;*.mermaid;*.dot;*.gv;*.txt":
                Kit.Id=="spectra"?"JCAMP-DX, XY|*.dx;*.jdx;*.jcm;*.csv;*.tsv;*.txt;*.xy":
                "CSV, TSV, Excel, MATLAB|*.csv;*.tsv;*.txt;*.xlsx;*.xls;*.xlsb;*.ods;*.mat";
            using(var dlg=new OpenFileDialog{Filter=filter,RestoreDirectory=true,InitialDirectory=w.Dir}){
                if(dlg.ShowDialog()!=DialogResult.OK)return;
                string path=Program.LocalPath(dlg.FileName);
                string suffix=Path.GetExtension(path).TrimStart('.').ToLowerInvariant();
                bool packed=new[]{"mat","xlsx","xls","xlsb","ods"}.Contains(suffix);
                Program.Check(new FileInfo(path).Length<=16*1024*1024,T("File exceeds 16 MiB.","上限は 16 MiB です。"));
                string blob=packed?Convert.ToBase64String(File.ReadAllBytes(path)):null;
                string data=packed?Path.GetFileName(path):Writing.Read(path,2000000);
                binary=blob;ext=suffix;source.ReadOnly=packed;source.Text=WindowsLines(data);
                if(Kit.Id=="diagrams")ActionBox.SelectedIndex=suffix=="dot"||suffix=="gv"?1:0;
                ResetResult();
            }
        }
        async void Background(Action<CancellationToken> work,Action done,string failure){
            using(var job=new CancellationTokenSource()){
                active=job;Buttons();
                try{
                    await Task.Run(()=>work(job.Token));
                    if(!closing)done();
                }catch(Exception e){
                    if(!closing){
                        RefreshKit();Status.Text=failure;
                        summary.Text=failure+"\r\n"+e.GetBaseException().Message;
                    }
                }finally{
                    active=null;
                    if(closing)Close();
                    else Buttons();
                }
            }
        }
        void Manage(bool install){
            var kit=Kit;
            string prompt=install?T("Download from python.org and PyPI and enable this tool?","python.org と PyPI から取得し、この機能を有効にしますか？")+
                "\n\n"+kit.Contents+"\n"+kit.Size(ja):T("Remove this tool? Files shared by other tools and saved figures will be kept.",
                "この機能の追加ファイルを削除しますか？ 他の機能が使う部品と原稿に保存した図は残ります。");
            if(MessageBox.Show(this,prompt,Text,MessageBoxButtons.OKCancel,MessageBoxIcon.Question)!=DialogResult.OK)return;
            string caption=install?T("Installing…  ","追加中…  "):T("Removing…","削除中…");
            Status.Text=caption;
            IProgress<string> progress=new Progress<string>(s=>{
                if(!IsDisposed&&!closing&&active!=null)Status.Text=caption+s;
            });
            Background(ct=>{if(install)Install(kit,progress.Report,ct);else Uninstall(kit);},()=>{
                enabled.Checked=install;RefreshKit();
            },T("Could not change the installation. Check disk space, connection and other tool windows.",
                "変更できませんでした。空き容量、接続、ほかの研究ツールの実行状況を確認してください。"));
        }
        void Calculate(){
            var kit=Kit;
            var req=new ResearchKit.Request{mode=Operation,ext=ext,file=binary,data=binary==null?source.Text:"",
                sheet=sheet.Text.Trim(),x=x.Text.Trim(),y=y.Text.Trim(),xlabel=xlabel.Text.Trim(),
                ylabel=ylabel.Text.Trim(),option=option.Text.Trim(),
                sigma=kit.Id=="regression"?sigma.Text.Trim():""};
            // Do not embed the values of controls left over from another tool.
            if(!fields.Controls.Contains(x))req.x="";
            if(!fields.Controls.Contains(y))req.y="";
            if(!fields.Controls.Contains(sheet))req.sheet="";
            if(!fields.Controls.Contains(xlabel))req.xlabel=req.ylabel="";
            if(!fields.Controls.Contains(option))req.option="";
            ResetResult();
            Status.Text=T("Running…","計算中…");
            ResearchKit.Result output=null;
            Background(ct=>output=Execute(kit,req,ct),()=>{
                if(output.png!=null){
                    using(var bytes=new MemoryStream(Convert.FromBase64String(output.png)))
                    using(var png=Image.FromStream(bytes))picture.Image=new Bitmap(png);
                }
                summary.Text=WindowsLines(output.text+(output.math==null?"":"\n\n"+output.math));
                result=output;computed=req;
                Status.Text=w.start==w.end?T("Review the result before inserting.","結果を確認して挿入してください。"):
                    T("Inserting replaces the selected text.","挿入すると原稿の選択範囲が置き換わります。");
            },T("Could not compute this result. Check the input and options.","計算できませんでした。入力内容と指定条件を確認してください。"));
        }
        void Save(bool asTable){
            if(keep.Checked){
                string data=computed.data.Replace("\r\n","\n");
                computed.data=data;
                if(Program.Utf8.GetByteCount(data)>65536||data.Count(c=>c=='\n')+(data.EndsWith("\n")?0:1)>4096||
                    data.IndexOfAny(new[]{'\r','\v','\f','\u0085','\u2028','\u2029','\0'})>=0){
                    Status.Text=T("To keep inputs, use text up to 64 KiB and 4096 lines.",
                        "入力の保存は64 KiB・4096行までのテキストが対象です。");
                    return;
                }
            }
            string text=asTable?result.Table():result.math??Molecule.SaveFigure(w,Kit.Id,result.svg);
            Done(w.InsertCalculation(text,keep.Checked?computed:null));
        }
    }
}
