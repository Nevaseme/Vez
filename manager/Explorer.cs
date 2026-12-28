// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32;

internal static partial class Manager {
    // The stable launcher resolves the active version and its profile. Never
    // register a versioned Zed.exe or change the default program for a file.
    const string Verb=@"*\shell\Nevaseme.ZedTypst";
    const string ApplicationKey=@"Applications\Zed-Typst-Manager.exe";
    const string Owner="ZedTypstOwner";
    static readonly string[] SupportedTypes={".typ",".md",".markdown"};
    static string MenuLabel {get{return I18n.T("Vez で開く","Open with Vez");}}
    static string OpenCommand {get{return Quote(Controller)+" --launch \"%1\"";}}
    static string Classes {
        get {
#if TEST
            if(AppKey==null)throw new InvalidOperationException("Missing test registry");
            return AppKey+".Explorer";
#else
            return @"Software\Classes";
#endif
        }
    }
    static string CommandKey(string name){return name==Verb?"command":@"shell\open\command";}
    static bool OwnsEntry(RegistryKey key,string name){
        if(key==null||key.GetValue(Owner) as string!=Controller)return false;
        using(var command=key.OpenSubKey(CommandKey(name)))
            return command==null||command.GetValue("")==null||command.GetValue("") as string==OpenCommand;
    }
    internal static bool ExplorerMenuEnabled(){
#if TEST
        if(AppKey==null)return false;
#endif
        using(var key=Registry.CurrentUser.OpenSubKey(Classes+"\\"+Verb)){
            if(!OwnsEntry(key,Verb))return false;
            using(var cmd=key.OpenSubKey("command"))return cmd!=null&&cmd.GetValue("") as string==OpenCommand;
        }
    }
    [DllImport("shell32.dll")]
    static extern void SHChangeNotify(int change,uint flags,IntPtr item1,IntPtr item2);
    static void ExplorerChanged(){
#if !TEST
        SHChangeNotify(0x08000000,0,IntPtr.Zero,IntPtr.Zero); // SHCNE_ASSOCCHANGED
#endif
    }
    static void RefreshExplorerLabel(){
        if(!ExplorerMenuEnabled())return;
        using(var key=Registry.CurrentUser.OpenSubKey(Classes+"\\"+Verb,true))
            if(OwnsEntry(key,Verb))key.SetValue("",MenuLabel);
        using(var key=Registry.CurrentUser.OpenSubKey(Classes+"\\"+ApplicationKey,true))
            if(OwnsEntry(key,ApplicationKey))key.SetValue("FriendlyAppName","Vez");
        ExplorerChanged();
    }
    static void DropEmpty(RegistryKey parent,string path){
        using(var key=parent.OpenSubKey(path))
            if(key==null||key.ValueCount!=0||key.SubKeyCount!=0)return;
        parent.DeleteSubKey(path,false);
    }
    static bool RemoveEntry(string name){
        string path=Classes+"\\"+name;
        using(var key=Registry.CurrentUser.OpenSubKey(path))
            if(!OwnsEntry(key,name))return false;
        using(var key=Registry.CurrentUser.OpenSubKey(path,true)){
            if(!OwnsEntry(key,name))return false;
            string command=CommandKey(name);
            using(var cmd=key.OpenSubKey(command,true))if(cmd!=null)cmd.DeleteValue("",false);
            DropEmpty(key,command);
            if(name==Verb){
                key.DeleteValue("",false);
                key.DeleteValue("Icon",false);
            }else{
                DropEmpty(key,@"shell\open");
                DropEmpty(key,"shell");
                key.DeleteValue("FriendlyAppName",false);
                using(var types=key.OpenSubKey("SupportedTypes",true))
                    if(types!=null)foreach(string ext in SupportedTypes)types.DeleteValue(ext,false);
                DropEmpty(key,"SupportedTypes");
            }
            key.DeleteValue(Owner,false);
        }
        DropEmpty(Registry.CurrentUser,path);
        return true;
    }
    static void RemoveExplorerMenu(bool required=false){
#if TEST
        if(AppKey==null)return;
#endif
        bool changed=false;
        foreach(string name in new[]{Verb,ApplicationKey}){
            try{changed|=RemoveEntry(name);}
            catch(Exception e){
                // A locked shell entry must not interrupt an editor restore.
                if(required)throw;
                WriteLog("Explorer: "+e.Message);
            }
        }
        if(changed)ExplorerChanged();
    }
    static void AddExplorerMenu(Selection s){
        if(Integrated||!s.tabs||s.current==null)
            throw new IOException(I18n.T("別インストール時のみ利用できます。","Requires a separate installation."));
        if(Feed.Hash(Controller)!=s.current.manager)throw new IOException(Changed);
        foreach(string name in new[]{Verb,ApplicationKey})
            using(var key=Registry.CurrentUser.OpenSubKey(Classes+"\\"+name))
                if(key!=null&&!OwnsEntry(key,name))
                    throw new IOException(I18n.T("既存の登録を保護するため、右クリックメニューを追加できません。","Cannot replace an existing File Explorer entry."));
        try{
            using(var key=Registry.CurrentUser.CreateSubKey(Classes+"\\"+ApplicationKey)){
                key.SetValue(Owner,Controller);
                key.SetValue("FriendlyAppName","Vez");
                using(var types=key.CreateSubKey("SupportedTypes"))
                    foreach(string ext in SupportedTypes)types.SetValue(ext,"");
                using(var command=key.CreateSubKey(CommandKey(ApplicationKey)))command.SetValue("",OpenCommand);
            }
            using(var key=Registry.CurrentUser.CreateSubKey(Classes+"\\"+Verb)){
                key.SetValue(Owner,Controller);
                key.SetValue("",MenuLabel);
                key.SetValue("Icon",Quote(Controller)+",0");
                using(var command=key.CreateSubKey("command"))command.SetValue("",OpenCommand);
            }
        }catch{
            RemoveExplorerMenu();
            throw;
        }
        ExplorerChanged();
    }
}
