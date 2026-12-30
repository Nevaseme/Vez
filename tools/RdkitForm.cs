// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Drawing;
using System.IO;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace TypstTools {
    internal sealed class RdkitForm:ToolForm {
        readonly Writing w;
        readonly bool ja,colors;
        readonly CheckBox enabled=new CheckBox{AutoSize=true,Margin=new Padding(5,10,12,0)};
        readonly CheckBox keep=new CheckBox{AutoSize=true,Dock=DockStyle.Bottom};
        readonly TextBox input=new TextBox{Dock=DockStyle.Top,MaxLength=256};
        readonly PictureBox image=new PictureBox{Dock=DockStyle.Fill,BackColor=Color.White,SizeMode=PictureBoxSizeMode.Zoom};
        readonly TextBox details=new TextBox{Dock=DockStyle.Bottom,Multiline=true,ReadOnly=true,BackColor=Color.White,
            Height=186,ScrollBars=ScrollBars.Vertical};
        readonly Button install,remove,calculate,svg,table;
        Rdkit.Result result;
        CancellationTokenSource active;
        bool closing;
        internal Func<bool> Installed=()=>Rdkit.Tool.Installed;
        internal Func<bool> HasFiles=()=>Rdkit.Tool.AnyVersion;
        internal Action<Action<int>,CancellationToken> Install=(progress,cancel)=>{
            Rdkit.Tool.Install((asset,path,token)=>asset.Download(path,token),progress,Rdkit.Probe,cancel);
            Rdkit.Tool.Remove(true);
        };
        internal Action Remove=()=>Rdkit.Tool.Remove();
        internal Func<string,bool,CancellationToken,Rdkit.Result> Evaluate=Rdkit.Evaluate;
        string T(string en,string jp){return ja?jp:en;}
        internal RdkitForm(Writing writing,Molecule molecule):base("RDKit "+Rdkit.Version){
            w=writing;ja=w.japanese;colors=molecule.Colors;
            MinimumSize=new Size(690,520);
            enabled.Text=T("Use RDKit","RDKit を使用");enabled.Checked=w.rdkit;
            TopBar.Controls.Add(enabled);
            install=Add(TopBar,T("Install RDKit…","RDKit を追加…"),()=>Manage(true));
            remove=Add(TopBar,T("Remove files…","追加ファイルを削除…"),()=>Manage(false));
            input.Text=molecule.Type<3?molecule.Input:"";
            input.AccessibleName=T("Name or SMILES","物質名または SMILES");
            details.AccessibleName=T("Calculated properties","計算結果");
            keep.Text=T("Include input as source comments","入力を原稿のコメントに残す");
            keep.Visible=w.keepInputs;keep.Checked=w.inputs!=null;
            Body.Controls.Add(image);Body.Controls.Add(details);Body.Controls.Add(input);Body.Controls.Add(keep);
            ((Button)CancelButton).Text=T("Close","閉じる");
            calculate=Add(Footer,T("Calculate","計算"),Calculate,true);
            svg=Add(Footer,T("Insert SVG","SVG を挿入"),()=>Insert(true));
            table=Add(Footer,T("Insert table","表を挿入"),()=>Insert(false));
            AcceptButton=calculate;
            enabled.CheckedChanged+=(s,e)=>{w.rdkit=enabled.Checked;ResetView();};
            input.TextChanged+=(s,e)=>ResetView();
            Shown+=(s,e)=>{ResetView();input.Focus();};
            FormClosing+=(s,e)=>{
                if(active==null)return;
                e.Cancel=true;closing=true;active.Cancel();
                Status.Text=T("Stopping…","中止しています…");
            };
        }
        protected override void Dispose(bool disposing){
            if(disposing&&image.Image!=null){image.Image.Dispose();image.Image=null;}
            base.Dispose(disposing);
        }
        void ResetView(){
            result=null;
            if(image.Image!=null){image.Image.Dispose();image.Image=null;}
            details.Clear();
            bool ready=Installed(),files=ready||HasFiles();
            install.Visible=!ready;
            install.Text=files&&!ready?T("Update RDKit…","RDKit を更新…"):T("Install RDKit…","RDKit を追加…");
            remove.Visible=files;
            if(!ready)details.Text=T("Optional local calculations and 2D drawings. Download 58 MiB. Installed size about 140 MiB.",
                "分子の物性計算と構造式の描画をこの PC で行います。ダウンロードは約 58 MiB、展開後は約 140 MiB です。");
            Status.Text=!ready?T("Install to use RDKit. Regular drawing works without it.","通常の構造式の描画に RDKit は不要です。"):
                !enabled.Checked?T("Disabled. Installed files are kept.","オフです。追加ファイルは保持されています。"):
                T("Enter one name or SMILES. Calculated values are estimates.","物質名または SMILES を 1 件入力してください。計算結果は推定値です。");
            ControlsFor(ready);
        }
        void ControlsFor(bool ready){
            bool idle=active==null;
            TopBar.Enabled=input.Enabled=idle;
            calculate.Enabled=idle&&ready&&enabled.Checked&&input.Text.Trim()!="";
            svg.Enabled=table.Enabled=idle&&result!=null;
        }
        async void Run(Action<CancellationToken> work,Action done,string failure){
            using(var job=new CancellationTokenSource()){
                active=job;ControlsFor(false);
                try{
                    await Task.Run(()=>work(job.Token));
                    if(!closing)done();
                }catch(Exception ex){
                    if(!closing){
                        ResetView();
                        Status.Text=failure;
                        details.Text=failure+"\r\n"+ex.GetBaseException().Message;
                    }
                }finally{
                    active=null;
                    if(closing)Close();
                    else ControlsFor(Installed());
                }
            }
        }
        void Manage(bool add){
            string message=add?T(
                "Download Python, RDKit, NumPy and Pillow from python.org and PyPI for Vez only? About 58 MiB to download and 140 MiB installed. This enables RDKit and replaces its previous version.",
                "Python、RDKit、NumPy、Pillow を python.org と PyPI から Vez 専用に取得しますか？ 約 58 MiB、展開後約 140 MiB です。取得後に RDKit をオンにし、旧版があれば置き換えます。"):
                T("Remove the RDKit files installed by Vez? Saved figures and manuscripts will be kept.",
                  "Vez が追加した RDKit 一式を削除しますか？ 保存した図と原稿は残ります。");
            if(MessageBox.Show(this,message,Text,MessageBoxButtons.OKCancel,MessageBoxIcon.Question)!=DialogResult.OK)return;
            IProgress<int> progress=new Progress<int>(i=>{
                if(!IsDisposed&&active!=null&&!closing)Status.Text=T("Downloading and verifying ","取得・検証中 ")+i+" / 4";
            });
            Status.Text=add?T("Installing…","追加中…"):T("Removing…","削除中…");
            Run(token=>{if(add)Install(progress.Report,token);else Remove();},()=>{
                enabled.Checked=add;
                ResetView();
            },add?T("Installation failed. Check your connection and disk space.","追加できませんでした。接続と空き容量をご確認ください。"):
                T("Removal stopped. Check for modified files or other running tools.","削除を中止しました。ファイルの変更や他のツールの実行状況をご確認ください。"));
        }
        void Calculate(){
            string query=input.Text.Trim();
            if(ChemicalNames.Choices(query)!=null){
                Status.Text=T("Specify one isomer.","異性体を指定してください。");return;
            }
            var smiles=ChemicalNames.Resolve(query);
            if(!Molecule.Valid(smiles)){Status.Text=T("Check the name or SMILES.","物質名または SMILES を確認してください。");return;}
            Rdkit.Result fresh=null;
            Status.Text=T("Calculating…","計算中…");
            Run(token=>fresh=Evaluate(smiles,colors,token),()=>{
                using(var stream=new MemoryStream(Convert.FromBase64String(fresh.png)))
                using(var decoded=Image.FromStream(stream)){
                    if(image.Image!=null)image.Image.Dispose();
                    image.Image=new Bitmap(decoded);
                }
                string[] labels=fresh.Labels(ja);
                for(int i=0;i<labels.Length;i++)labels[i]+="    "+fresh.fields[i];
                details.Lines=labels;
                result=fresh;
                Status.Text=T("Calculated locally. Check the structure before inserting.","この PC で計算しました。構造を確認してから挿入してください。");
            },T("Calculation failed. Check the name and SMILES.","計算できませんでした。物質名と SMILES を確認してください。"));
        }
        void Insert(bool drawing){
            var molecule=new Molecule{Input=input.Text.Trim(),Colors=colors};
            string source=drawing?molecule.Image(w,Convert.FromBase64String(result.svg)):result.Table(ja);
            Done(w.InsertCalculation(source,keep.Checked?new ResearchKit.Request{
                mode="rdkit",option=colors?"color":"mono",data=ChemicalNames.Resolve(molecule.Input)
            }:null));
        }
    }
}
