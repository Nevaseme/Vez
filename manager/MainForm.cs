// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Windows.Forms;

internal sealed partial class MainForm:ManagerWindow {
    readonly Label title,detail,status;
    readonly Button primary,update,menu,details;
    readonly UpdateSwitch autoUpdate;
    readonly ToolTip hints=new ToolTip();
    readonly ProgressBar bar;
    readonly ContextMenuStrip options;
    readonly ToolStripMenuItem change,restore,previous,repair,integrate,versions,importProfile;
    readonly Timer timer=new Timer{Interval=600};
    bool setting,waiting,updated,leaving;
    string last,failedRestart;
    Selection displayState;
    DateTime displayStamp;
    Process job;

    Label LabelAt(int x,int y,int w,int h,Font font,Color color,Color bg){
        return Place(new Label{ForeColor=color,BackColor=bg,TextAlign=ContentAlignment.MiddleLeft,
            Font=font,UseMnemonic=false,AutoEllipsis=true},x,y,w,h);
    }
    Button ButtonAt(string text,int x,int y,int w,Action action,Kind style=Kind.Normal,string glyph=null){
        var b=Place(new Command(this,text,style,glyph),x,y,w,36);
        b.Click+=(o,e)=>Safe(action);
        return b;
    }
    protected override void OnPaint(PaintEventArgs e){
        base.OnPaint(e);
        var g=e.Graphics;
        Round(g,Box(24,82,514,130),10,Surface,Line);
        using(var pen=new Pen(Line))g.DrawLine(pen,Px(41),Px(152),Px(521),Px(152));
    }
    void Safe(Action action){
        try{action();}catch(Exception ex){MessageBox.Show(this,ex.Message,Text,MessageBoxButtons.OK,MessageBoxIcon.Warning);}
    }
    void Start(string cmd,string path=null){job=Manager.StartWorker(cmd,path);last="";RefreshState();}
    void Launch(string doc){Manager.Launch(doc);Close();}
    static void Open(string value){Process.Start(new ProcessStartInfo(value){UseShellExecute=true});}
    bool Confirm(string text){return MessageBox.Show(this,text,Text,MessageBoxButtons.OKCancel,MessageBoxIcon.Information,MessageBoxDefaultButton.Button2)==DialogResult.OK;}
    ToolStripMenuItem Item(string label,Action click=null,ToolStripMenuItem parent=null){
        var item=new ToolStripMenuItem(label);
        if(click!=null)item.Click+=(o,e)=>Safe(click);
        else{
            var sub=(ToolStripDropDownMenu)item.DropDown;
            sub.ShowImageMargin=false;
            sub.Renderer=options.Renderer;
            sub.Font=Font;
        }
        item.Padding=new Padding(Px(3),Px(4),Px(3),Px(4));
        item.ForeColor=Ink;
        (parent==null?options.Items:parent.DropDownItems).Add(item);
        return item;
    }
    void Repair(){
#if TEST
        if(Environment.GetEnvironmentVariable("ZTM_CAPTURE")=="1"){
            File.WriteAllText(Path.Combine(Manager.Root,"repair-prompt.txt"),"shown");
            return;
        }
#endif
        if(Confirm(I18n.T("最新版をダウンロードして Zed Typst を修復しますか？ 原稿と設定は残ります。",
            "Download the latest release to repair Zed Typst? Your documents and settings will be kept.")))Start("repair");
    }
    static readonly Size DesignSize=new Size(562,282);
    internal MainForm(Point? location,bool modify=false):base(DesignSize){
        StartPosition=FormStartPosition.CenterScreen;
        FormBorderStyle=FormBorderStyle.FixedSingle;
        ClientSize=Box(0,0,DesignSize.Width,DesignSize.Height).Size;
        if(location.HasValue){
            updated=true;
            var area=Screen.FromPoint(location.Value).WorkingArea;
            StartPosition=FormStartPosition.Manual;
            Location=new Point(Math.Max(area.Left,Math.Min(location.Value.X,area.Right-Width)),
                Math.Max(area.Top,Math.Min(location.Value.Y,area.Bottom-Height)));
        }
        Text="Zed Typst Manager "+Manager.AppVersion;
        title=LabelAt(22,14,330,30,Heading,Ink,BackColor);
        detail=LabelAt(23,45,330,20,Small,Muted,BackColor);
        primary=ButtonAt("",366,23,172,()=>Launch(null),Kind.Primary);
        primary.Font=Strong;
        LabelAt(39,93,306,21,Strong,Ink,Surface).Text=I18n.T("更新","Updates");
        status=LabelAt(39,115,303,33,Small,Muted,Surface);
        status.TextAlign=ContentAlignment.TopLeft;
        details=Place(new Command(this,I18n.T("詳細","Details"),Kind.Quiet),271,115,72,32);
        details.BackColor=Surface;
        details.Visible=false;
        details.Click+=(o,e)=>MessageBox.Show(this,status.Text,I18n.T("更新","Updates"),MessageBoxButtons.OK);
        status.TextChanged+=(o,e)=>{
            var size=TextRenderer.MeasureText(status.Text,status.Font,new Size(Px(303),Int32.MaxValue),
                TextFormatFlags.WordBreak|TextFormatFlags.NoPrefix);
            bool clipped=size.Height>status.Height||size.Width>Px(303);
            status.Width=Px(clipped?227:303);
            details.Visible=clipped;
            hints.SetToolTip(status,clipped?status.Text:null);
        };
        bar=Place(new ProgressBar{Visible=false,MarqueeAnimationSpeed=35},41,148,294,3);
        update=ButtonAt(I18n.T("更新を確認","Check for updates"),350,99,171,()=>{
            if(failedRestart==null)Start("update");
            else{failedRestart=null;last=null;RefreshState();}
        });
        update.BackColor=Surface;
        autoUpdate=Place(new UpdateSwitch(this),33,153,496,54);
        autoUpdate.CheckedChanged+=(o,e)=>{
            if(!setting)Safe(()=>{try{Start(autoUpdate.Checked?"resume":"pause");}catch{last=null;RefreshState();throw;}});
        };
        ButtonAt(I18n.T("使い方","Help"),11,228,80,()=>Open(Feed.Page+(I18n.English?"#readme":"/blob/main/README.ja.md")),Kind.Quiet);
        options=new ContextMenuStrip{ShowImageMargin=false,Font=Font};
        if(!Contrast)options.Renderer=new MenuRenderer(this);
        restore=Item(I18n.T("公式 Zed に戻す…","Restore official Zed…"),()=>Start("official"));
        var launch=Item(I18n.T("起動とショートカット","Launch shortcuts"));
        change=Item("",()=>{
            if(!Manager.State().tabs)Start("tabs");
            else if(Confirm(I18n.T("Zed Typst のショートカットから公式 Zed を開きますか？ Zed Typst に戻すまで自動更新は休止します。",
                "Open official Zed from the Zed Typst shortcut? Automatic updates will pause until you switch back.")))Start("official");
        },launch);
        var shortcut=Item(I18n.T("デスクトップに作成","Create desktop shortcut"),()=>{
            Manager.Shortcut();status.Text=I18n.T("デスクトップに「Zed Typst」を作成しました。","Created Zed Typst on the desktop.");
        },launch);
        options.Opening+=(o,e)=>{
            shortcut.Visible=Manager.CanCreateShortcut();
            launch.Visible=shortcut.Available||change.Available;
        };
        var releases=Item(I18n.T("バージョン","Versions"));
        versions=Item(I18n.T("バージョンを選択…","Choose version…"),SelectVersion,releases);
        previous=Item("",()=>{
            if(Confirm(I18n.T("版を切り替え、自動更新を一時停止しますか？","Switch versions and pause automatic updates?")))Start("rollback");
        },releases);
        Item(I18n.T("リリース情報を開く","View release notes"),()=>Open(Feed.Page+"/releases/latest"),releases);
        var maintenance=Item(I18n.T("管理","Maintenance"));
        integrate=Item(I18n.T("今の Zed を置き換える…","Replace existing Zed…"),()=>{
            var path=Manager.PickEditor(this);if(path!=null)Start("integrate",path);
        },maintenance);
        importProfile=Item(I18n.T("公式 Zed の設定を取り込む…","Import settings from Zed…"),()=>{
            if(Confirm(I18n.T("Zed を終了してください。公式版の設定と拡張機能をコピーし、次回からそちらを使います。現在の設定は別に残ります。取り込みますか？",
                "Close Zed first. Use a copy of your original Zed settings and extensions starting next launch? Your current settings will be kept separately.")))Start("import-profile");
        },maintenance);
        repair=Item(I18n.T("修復…","Repair…"),Repair,maintenance);
        maintenance.DropDownItems.Add(new ToolStripSeparator());
        Item(I18n.T("インストール先を開く","Open install folder"),()=>Open(Manager.InstallDir),maintenance);
        Item(I18n.T("ログを開く","Open log"),()=>{
            string path=Path.Combine(Manager.Root,"manager.log");Open(File.Exists(path)?path:Manager.Root);
        },maintenance);
        options.Items.Add(new ToolStripSeparator());
        Item(I18n.English?"日本語":"English",SwitchLanguage);
        menu=ButtonAt(I18n.T("その他","More"),434,228,104,()=>options.Show(menu,new Point(menu.Width,menu.Height),ToolStripDropDownDirection.BelowLeft),Kind.Normal,"\uE70D");
        AcceptButton=primary;
        AllowDrop=true;
        DragEnter+=(o,e)=>{if(e.Data.GetDataPresent(DataFormats.FileDrop))e.Effect=DragDropEffects.Copy;};
        DragDrop+=(o,e)=>Safe(()=>{
            var files=(string[])e.Data.GetData(DataFormats.FileDrop);
            if(files.Length!=1||Manager.State().current==null)throw new Exception(I18n.T("インストール後、ファイルかフォルダーを1つドロップしてください。","After installation, drop a single file or folder here."));
            Launch(files[0]);
        });
        Shown+=(o,e)=>Safe(()=>{
            RefreshState();
            if(leaving||IsDisposed)return;
            timer.Start();
            if(!modify)Manager.Auto();
            else if(menu.Enabled)Repair();
            else MessageBox.Show(this,I18n.T("更新が完了してからやり直してください。","Wait for the update to finish and try again."),Text);
        });
        var nextCheck=DateTime.UtcNow.AddHours(6).AddSeconds(15);
        timer.Tick+=(o,e)=>{
            try{
                if(DateTime.UtcNow>=nextCheck){
                    Manager.Auto();
                    nextCheck=DateTime.UtcNow.AddHours(6).AddSeconds(15);
                }
                RefreshState();
            }catch(IOException){}catch(Exception ex){status.Text=ex.Message;timer.Stop();}
        };
        FormClosed+=(o,e)=>{timer.Dispose();options.Dispose();hints.Dispose();if(job!=null)job.Dispose();};
#if TEST
        Shown+=(o,e)=>{
            if(!leaving&&Environment.GetEnvironmentVariable("ZTM_CAPTURE")=="1")BeginInvoke(new Action(()=>{
                CheckRestore();
                using(var img=new Bitmap(Width,Height)){
                    DrawToBitmap(img,new Rectangle(0,0,Width,Height));
                    img.Save(Path.Combine(Manager.Root,"ui.png"));
                }
                Close();
            }));
        };
#endif
    }
    void SwitchLanguage(){
        I18n.Switch();Close();
    }
    void SelectVersion(){
        using(var dialog=new Versions(Manager.State().Active().tag)){
            if(dialog.ShowDialog(this)!=DialogResult.OK)return;
            if(Confirm(dialog.Selected+"\n\n"+I18n.T("選択した版に切り替え、自動更新を一時停止しますか？","Use this release and pause automatic updates?")))
                Start("select-"+dialog.Selected);
        }
    }
    void RefreshState(){
        // A minimized window has a zero client area. Leave its restore bounds
        // and pending worker result untouched until the next visible tick.
        if(leaving||WindowState==FormWindowState.Minimized)return;
        bool done=job!=null&&job.HasExited;
        bool busy=(job!=null&&!done)||Manager.Busy();
        // The idle timer only needs a display snapshot. Workers and launches
        // always load fresh records, and a completed job forces another read.
        var stamp=File.GetLastWriteTimeUtc(Path.Combine(Manager.Root,"state.json"));
        if(displayState==null||stamp!=displayStamp||busy||waiting||done||last==null){
            displayState=Manager.State();
            displayStamp=stamp;
        }
        var s=displayState;
        if(s.current==null){Close();return;}
        // Never interrupt a modal choice or replace the UI before the worker
        // has committed the new controller and released the update lock.
        bool newer=Manager.NewManager(s.current);
        if(!newer)failedRestart=null;
        if(newer&&!busy&&Enabled&&!options.Visible&&failedRestart!=s.current.manager){
            try{
                Manager.OpenManager(Location);
                leaving=true;
            }catch(Exception ex){
                failedRestart=s.current.manager;
                Manager.WriteLog("Manager restart: "+ex.Message);
            }
            if(leaving){Close();return;}
        }
        bool integrated=Manager.Integrated,pending=Manager.Pending;
        var key=String.Join("|",s.Active().directory,s.current.manager,busy,s.tabs,s.auto,integrated,pending,failedRestart);
        bool changed=last!=key;
        if(changed||done){
            last=key;
            title.Text=s.tabs?"Zed Typst":I18n.T("公式 Zed","Official Zed");
            Invalidate();
            string mode=integrated?I18n.T("  ·  既存の Zed を置換済み","  ·  Replaces existing Zed"):"";
            detail.Text=s.tabs?I18n.T("Zed 本体 ","Zed ")+s.Active().Version()+mode:
                I18n.T("Zed Typst を休止中","Zed Typst is paused");
            primary.Text=s.tabs?I18n.T("Zed Typst を起動","Open Zed Typst"):I18n.T("公式 Zed を起動","Open official Zed");
            primary.Enabled=!busy;
            integrate.Visible=!integrated;
            importProfile.Visible=!busy&&Manager.CanImportLegacyProfile(s);
            integrate.Enabled=versions.Enabled=!busy;
            menu.Enabled=!busy;
            setting=true;autoUpdate.Checked=s.tabs&&s.auto;setting=false;
            autoUpdate.Enabled=update.Enabled=s.tabs&&!busy;
            repair.Enabled=!busy;
            update.Text=failedRestart!=null?I18n.T("再試行","Retry"):I18n.T("更新を確認","Check for updates");
            if(failedRestart!=null)update.Enabled=!busy;
            restore.Visible=integrated;
            change.Visible=!integrated&&(!s.tabs||Manager.Official!=null);
            change.Text=s.tabs?I18n.T("起動先を公式 Zed に変更","Open official Zed by default"):
                I18n.T("起動先を Zed Typst に戻す","Open Zed Typst by default");
            versions.Enabled=!busy&&!pending;
            previous.Visible=s.previous!=null&&s.previous.tag!=s.current.tag;
            previous.Text=s.previous!=null&&s.Active().Revision()<(s.usePrevious?s.current:s.previous).Revision()?
                I18n.T("新しい版に戻す…","Return to newer version…"):I18n.T("前の版に戻す…","Previous version…");
            previous.Enabled=versions.Enabled;
        }
        if(changed||waiting||busy||done){
            var n=Manager.Status();
            // Don't repeat a previous session's update message on every launch.
            string checkedPath=Path.Combine(Manager.Root,"checked");
            string idle=!s.tabs?I18n.T("Zed Typst の更新を休止中","Zed Typst updates paused"):
                File.Exists(checkedPath)?I18n.T("前回の確認  ","Last check  ")+File.GetLastWriteTime(checkedPath).ToString("yyyy-MM-dd  HH:mm"):
                I18n.T("まだ確認していません","Not checked yet");
            status.ForeColor=!busy&&n!=null&&n.error&&!pending?Error:Muted;
            if(!busy&&failedRestart!=null){
                status.ForeColor=Error;
                status.Text=I18n.T("新しい Manager を起動できませんでした。","Could not start the new Manager.");
            }
            else if(!busy&&pending)status.Text=Manager.RestartMessage;
            else if(busy)status.Text=n!=null&&n.percent<100?n.text:I18n.T("確認中…","Checking…");
            else if(updated&&(n==null||!n.error))status.Text=I18n.T("Manager を ","Updated Manager to ")+Manager.AppVersion+I18n.T(" に更新しました。",".");
            else if(n!=null&&(waiting||done||n.error))status.Text=n.text;
            else status.Text=idle;
            updated=false;
            bar.Visible=busy;
            if(busy){
                bool known=n!=null&&n.percent>=4&&n.percent<100;
                bar.Style=known?ProgressBarStyle.Continuous:ProgressBarStyle.Marquee;
                if(known)bar.Value=n.percent;
            }
        }
        waiting=busy;
        if(done){job.Dispose();job=null;}
    }
}
