// SPDX-License-Identifier: GPL-3.0-or-later
// Compile only SetupForm.cs with this file. The installer, network client,
// registry and updater are deliberately absent from this test process.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Windows.Forms;

class Form:System.Windows.Forms.Form {
    protected override bool ShowWithoutActivation {get{return true;}}
}
static class I18n {
    public static bool English=true;
    public static string T(string ja,string en){return English?en:ja;}
}
static class MessageBox {
    public static DialogResult Show(params object[] args){
        if(args.Contains(MessageBoxButtons.OKCancel))return DialogResult.OK;
        throw new Exception("Unexpected Setup error: "+String.Join(" ",args));
    }
}
class FolderBrowserDialog:IDisposable {
    public string Description,SelectedPath;
    public bool ShowNewFolderButton;
    public DialogResult ShowDialog(Form owner){
        SelectedPath=Manager.Root;Manager.hit="browse";return DialogResult.OK;
    }
    public void Dispose(){}
}
static class Manager {
    public const string AppVersion="test";
    public static string Root,hit,InstallDir,InstallPath;
    public static bool Integrated,Pending=false,repair,upgrade;
    public class Profile { public object current; public bool tabs=true,usePrevious; }
    public class Note {public bool error {get;set;} public int percent {get;set;} public string text {get;set;}}
    public static Note Status(){return null;}
    static Profile profile;
    public static Profile State(){return profile;}
    public static bool NeedsRepair(object value,out bool legacy){legacy=false;return repair;}
    public static bool NeedsFeedUpdate(object value){return upgrade;}
    public static bool ExplorerMenuEnabled(){return false;}
    public static string PickEditor(Form owner){hit="choose";return InstallPath;}
    public static void Launch(string path){hit="launch";}
    public static void Maintain(string command){hit=command;}
    public static int RestoreFromSetup(){hit="restore";Integrated=false;return 0;}
    public static Process StartInstall(string path,bool replace,bool fix,string editor,bool previous,bool update){
        hit=previous?"previous":fix?"repair":update?"update":replace?"replace":"install";
        return null;
    }
    static HashSet<string> seen=new HashSet<string>(),tested=new HashSet<string>();
    static SetupForm Open(bool installed){
        profile.current=installed?new object():null;
        var form=new SetupForm{ShowInTaskbar=false,Opacity=0,Visible=true};
        foreach(var c in form.Controls.Cast<Control>().Where(c=>c.Visible&&(c is ButtonBase||c is LinkLabel)))seen.Add(c.Text);
        return form;
    }
    static void Press(SetupForm form,string label,string expected){
        hit=null;
        var c=form.Controls.Cast<Control>().Single(x=>x.Text==label);
        if(!c.CanSelect)throw new Exception("Unavailable: "+label);
        if(c is CheckBox)
            typeof(CheckBox).GetMethod("OnClick",BindingFlags.NonPublic|BindingFlags.Instance).Invoke(c,new object[]{EventArgs.Empty});
        else if(c is RadioButton)((RadioButton)c).PerformClick();
        else ((IButtonControl)c).PerformClick();
        if(hit!=expected)throw new Exception(label+" called "+hit+" instead of "+expected);
        tested.Add(label);
    }
    [STAThread] static int Main(string[] args){
        try{
            Application.SetUnhandledExceptionMode(UnhandledExceptionMode.ThrowException);
            Root=InstallDir=args[0];InstallPath=Path.Combine(Root,"Zed.exe");
            profile=new Profile();
            string explorer="Add “Open with Vez” to the right-click menu";
            using(var f=Open(false)){
                Press(f,"Browse…","browse");Press(f,"Select Zed.exe…","choose");
                Press(f,"Install as a separate editor",null);Press(f,explorer,null);
                Press(f,"Replace existing Zed",null);Press(f,"Install","replace");
            }
            using(var f=Open(false))Press(f,"Install","install");
            profile.usePrevious=true;
            using(var f=Open(true)){
                Press(f,"日本語","language");Press(f,explorer,"explorer-on");
                Press(f,"Return to newer version","previous");
            }
            using(var f=Open(true))Press(f,"Repair","repair");
            using(var f=Open(true))Press(f,"Uninstall","uninstall");
            using(var f=Open(true))Press(f,"Open Vez","launch");
            profile.tabs=false;
            using(var f=Open(true)){
                Press(f,"Switch to Vez","tabs");Press(f,"Open official Zed","launch");
            }
            Integrated=true;
            using(var f=Open(true))Press(f,"Restore official Zed","restore");
            repair=true;
            using(var f=Open(true))Press(f,"Reinstall","repair");
            repair=false;upgrade=true;
            using(var f=Open(true))Press(f,"Update","update");
            seen.ExceptWith(tested);
            if(seen.Count!=0)throw new Exception("Untested Setup controls: "+String.Join(", ",seen));
            Console.WriteLine("PASS {0} Setup controls and states",tested.Count);
            return 0;
        }catch(Exception e){Console.Error.WriteLine(e);return 1;}
    }
}
