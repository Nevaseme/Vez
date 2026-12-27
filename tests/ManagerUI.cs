// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Drawing;
using System.IO;
using System.Windows.Forms;

// Compiled only into Manager.test.exe. No access to the user's installation.
internal sealed partial class MainForm {
    void CheckRepaint(){
        // A reused buffer can contain pixels from a different control. Exercise
        // the actual owner-draw path, including the unfilled edges and corners.
        foreach(Control c in Controls){
            if(!c.Visible||(!(c is Command)&&!(c is CheckBox)))continue;
            using(var bitmap=new Bitmap(c.Width,c.Height))
            using(var g=Graphics.FromImage(bitmap)){
                g.Clear(Color.Magenta);
                using(var paint=new PaintEventArgs(g,c.ClientRectangle))InvokePaint(c,paint);
                if(bitmap.GetPixel(0,0).ToArgb()==Color.Magenta.ToArgb())
                    throw new Exception("Stale background in "+c.Text);
            }
        }
    }
    void CheckManagerControls(){
        var state=Manager.State();
        var sampleLabel=I18n.T("サンプルを開く","Open sample");
        int switches=0;
        foreach(Control c in Controls){
            if(c.Text.Contains("F8")||c.Text==sampleLabel)
                throw new Exception("Preview guidance on the Manager home screen");
            if(!(c is CheckBox))continue;
            switches++;
            if(c.Text!=I18n.T("自動更新","Automatic updates")||!c.Visible||
                ((CheckBox)c).Checked!=(state.tabs&&state.auto))
                throw new Exception("Unexpected Manager setting: "+c.Text);
        }
        if(switches!=1)throw new Exception("Expected only the automatic update switch");
        int count=0;
        foreach(ToolStripItem item in options.Items){
            if(item.Text==sampleLabel)throw new Exception("Unexpected sample in More");
            var group=item as ToolStripMenuItem;
            if(group!=null&&group.HasDropDownItems)
                foreach(ToolStripItem child in group.DropDownItems)
                    if(child.Text==sampleLabel)throw new Exception("Unexpected sample in submenu");
            if(item is ToolStripMenuItem&&item.Available)count++;
        }
        if(count>5||versions.OwnerItem==null||versions.OwnerItem!=previous.OwnerItem||
           repair.OwnerItem==null||repair.OwnerItem!=integrate.OwnerItem||repair.OwnerItem==versions.OwnerItem)
            throw new Exception("Missing More menu groups");
        if(restore.Available!=Manager.Integrated||integrate.Available==Manager.Integrated||
           previous.Available!=(state.previous!=null&&state.current.tag!=state.previous.tag)||
           change.Available!=(!Manager.Integrated&&(!state.tabs||Manager.Official!=null)))
            throw new Exception("Incorrect installation actions");
        if(detail.Text.Contains(I18n.T("別インストール","Separate install"))||
           detail.Text.Contains(I18n.T("置換済み","Replaces existing Zed"))!=Manager.Integrated)
            throw new Exception("Unexpected installation mode label");
        options.Show(menu,new Point(0,menu.Height),ToolStripDropDownDirection.BelowLeft);
        if(change.OwnerItem.Available!=(change.Available||Manager.CanCreateShortcut()))
            throw new Exception("Unexpected launch menu visibility");
        using(var image=new Bitmap(options.Width,options.Height)){
            options.DrawToBitmap(image,new Rectangle(Point.Empty,options.Size));
            image.Save(Path.Combine(Manager.Root,"more.png"));
        }
        var sub=((ToolStripMenuItem)repair.OwnerItem).DropDown;
        ((ToolStripMenuItem)repair.OwnerItem).ShowDropDown();
        using(var image=new Bitmap(sub.Width,sub.Height)){
            sub.DrawToBitmap(image,new Rectangle(Point.Empty,sub.Size));
            image.Save(Path.Combine(Manager.Root,"maintenance.png"));
        }
        options.Close();
    }
    void CheckRestore(){
        timer.Stop();
        try{
            Size before=ClientSize;
            // A fresh release of the editor alone must not loop the Manager.
            if(Manager.NewManager(new Slot{managerVersion=Manager.AppVersion+".0"})||
                Manager.NewManager(new Slot{managerVersion="2.0.0.0"})||
                Manager.NewManager(new Slot())||
                !Manager.NewManager(new Slot{managerVersion="99.0.0.0"}))
                throw new Exception("Wrong Manager restart decision");
            if(Manager.OpenEditor("")||!Manager.OpenEditor("--launch")||
                Manager.OpenEditor("--manager")||Manager.OpenEditor("--sample"))
                throw new Exception("Wrong double-click or Manager launch behavior");
            if(!menu.Visible||primary.Right>before.Width||!Text.Contains("Manager "+Manager.AppVersion))
                throw new Exception("Install layout or Manager version");
            CheckRepaint();
            string saved=status.Text;
            status.Text=new string('W',240);
            if(!details.Visible||status.Right>details.Left||details.Right>update.Left)
                throw new Exception("Long update message has no accessible details");
            status.Text="OK";
            if(details.Visible||status.Width!=Px(303))throw new Exception("Update status did not reset");
            status.Text=saved;
            CheckManagerControls();
            WindowState=FormWindowState.Minimized;
            Size minimized=ClientSize;
            RefreshState();
            WindowState=FormWindowState.Normal;
            RefreshState();
            File.WriteAllText(Path.Combine(Manager.Root,"layout.txt"),
                String.Format("before={0} minimized={1} restored={2} buttonRight={3} menuBottom={4}",
                    before,minimized,ClientSize,primary.Right,menu.Bottom));
            if(!menu.Visible||!primary.Visible||!update.Visible||ClientSize.Width!=before.Width)
                throw new Exception("Installed layout after restore");
            if(Manager.State().tabs&&(!detail.Text.Contains(I18n.T("Zed 本体 ","Zed ")+Manager.State().Active().Version())||
               primary.Text!=I18n.T("Zed Typst を起動","Open Zed Typst")||title.Text!="Zed Typst"))
                throw new Exception("Missing editor identity");
            string managerOnly=Manager.UpdateMessage("1.0.0","1.0.0","99.1.0");
            if(managerOnly.Contains("1.0.0")||!managerOnly.Contains("Manager")||!managerOnly.Contains("99.1.0"))
                throw new Exception("Ambiguous Manager update");
            if(!Manager.UpdateMessage("1.0.0","1.1.0",Manager.AppVersion).Contains(I18n.T("Zed 本体 1.1.0","Zed 1.1.0")))
                throw new Exception("Ambiguous editor update");
            using(var icon=typeof(Manager).Assembly.GetManifestResourceStream("editor.ico"))
                if(icon==null||icon.Length<100)throw new Exception("Missing editor shortcut icon");
            foreach(Control c in Controls)
                if(c.Visible&&!ClientRectangle.Contains(c.Bounds))throw new Exception("Clipped control: "+c.Text);
            foreach(Control c in Controls)foreach(Control other in Controls)
                if(c!=other&&c.Visible&&other.Visible&&c.Bounds.IntersectsWith(other.Bounds))
                    throw new Exception("Overlap: "+c.Text+" / "+other.Text);
            File.WriteAllText(Path.Combine(Manager.Root,"layout.ok"),Manager.AppVersion);
        }catch(Exception ex){File.WriteAllText(Path.Combine(Manager.Root,"layout-error.txt"),ex.Message);}
        if(Environment.GetEnvironmentVariable("ZTM_CAPTURE")!="1")Close();
    }
}
