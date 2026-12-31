// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Windows.Forms;
using Microsoft.Win32;

internal static partial class Manager {
#if TEST
    // Never create an entry in Windows Settings from a test build.
    static string AppKey {
        get {
            Guid id;
            return Guid.TryParseExact(Environment.GetEnvironmentVariable("ZTM_TEST_REGISTRY"),"N",out id)
                ? @"Software\ZedTypst.Tests-"+id.ToString("N") : null;
        }
    }
#else
    static readonly string AppKey=@"Software\Microsoft\Windows\CurrentVersion\Uninstall\Nevaseme.ZedTypst";
#endif
    static string UninstallCommand {get{return Quote(Controller)+" --uninstall";}}
    static bool RegistrationMissing(Selection s){
        if(AppKey==null||s.current==null||String.IsNullOrEmpty(s.current.managerVersion))return false;
        try{
            var version=ControllerVersion(s.current);
            if(version<new Version(2,7,0,0))return false;
            using(var key=Registry.CurrentUser.OpenSubKey(AppKey))
                return key==null||key.GetValue("DisplayName") as string!="Vez"||
                    key.GetValue("DisplayVersion") as string!=DisplayVersion(version)||
                    key.GetValue("UninstallString") as string!=UninstallCommand||
                    key.GetValue("ModifyPath") as string!=Quote(Controller)+" --modify";
        }catch(Exception){return false;} // Windows Settings must not block an editor launch.
    }
    // Called under update.lock. Even on rollback the entry belongs to the
    // verified, installed controller, never to Setup or a copy in Downloads.
    static void RegisterApp(Selection s){
        try{
            if(!RegistrationMissing(s)||!File.Exists(Controller))return;
            PlainPath(Controller);
            if(Feed.Hash(Controller)!=s.current.manager)throw new IOException(Changed);
            using(var key=Registry.CurrentUser.CreateSubKey(AppKey)){
                key.SetValue("DisplayName","Vez");
                key.SetValue("Publisher","Nevaseme");
                key.SetValue("DisplayIcon",Quote(Controller)+",0");
                key.SetValue("InstallLocation",InstallDir);
                key.SetValue("URLInfoAbout",Feed.Page);
                key.SetValue("ModifyPath",Quote(Controller)+" --modify");
                key.SetValue("UninstallString",UninstallCommand);
                key.SetValue("DisplayVersion",DisplayVersion(ControllerVersion(s.current)));
            }
        }catch(Exception e){WriteLog("Installed apps: "+e.Message);}
    }
    static string ServerPath(string dir){return Path.Combine(dir,"runtime",TinymistVersion,"tinymist.exe");}
    // A separate installation seeds one absolute Tinymist path. Retain the
    // user's JSONC, including comments, custom binaries and key bindings.
    const string LastInstall="previous-location.json";
    static void ReconnectServer(){
        string record=Path.Combine(Root,LastInstall);
        if(!File.Exists(record))return;
        try{
            PlainPath(record);
            string old=ProgramPath(Feed.Read<string>(record));
            string file=Path.Combine(Data,@"config\settings.json");
            if(!String.Equals(old,InstallDir,StringComparison.OrdinalIgnoreCase)&&File.Exists(file)){
                PlainPath(file);
                var json=new System.Web.Script.Serialization.JavaScriptSerializer();
                string before="\"path\":"+json.Serialize(ServerPath(old));
                string after="\"path\":"+json.Serialize(ServerPath(InstallDir));
                var utf8=new UTF8Encoding(false,true);
                var bytes=File.ReadAllBytes(file);
                var text=utf8.GetString(bytes);
                if(text.Contains(before)){
                    var tmp=file+"."+Guid.NewGuid().ToString("N")+".new";
                    try{
                        File.WriteAllText(tmp,text.Replace(before,after),utf8);
                        if(!bytes.SequenceEqual(File.ReadAllBytes(file)))throw new IOException(Changed);
                        File.Replace(tmp,file,null);
                    }finally{if(File.Exists(tmp))File.Delete(tmp);}
                }
            }
            File.Delete(record);
        }catch(Exception e){WriteLog("Tinymist path: "+e.Message);}
    }
    static void UnregisterApp(){
        if(AppKey==null)return;
        using(var key=Registry.CurrentUser.OpenSubKey(AppKey)){
            if(key==null||key.GetValue("UninstallString") as string!=UninstallCommand)return;
        }
        Registry.CurrentUser.DeleteSubKey(AppKey,false);
    }

    // Move only the exact shortcuts created by the previous installer.
    // A missing desktop shortcut means the user already removed it.
    static void MigrateShortcut(bool desktop){
        string folder=ShortcutFolder(desktop);
        string old=Path.Combine(folder,"Zed Typst.lnk"),target=Path.Combine(folder,"Vez.lnk");
        if(OwnsShortcut(old,false)&&!File.Exists(target))File.Move(old,target);
    }
    static bool OwnsShortcut(string file,bool manage){
        if(!File.Exists(file)||(File.GetAttributes(file)&FileAttributes.ReparsePoint)!=0)return false;
        var link=(IShellLinkW)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("00021401-0000-0000-C000-000000000046")));
        var path=new StringBuilder(32768);
        var args=new StringBuilder(32768);
        try{
            ((System.Runtime.InteropServices.ComTypes.IPersistFile)link).Load(file,0);
            link.GetPath(path,path.Capacity,IntPtr.Zero,4); // SLGP_RAWPATH, do not resolve a moved shortcut.
            link.GetArguments(args,args.Capacity);
        }finally{Marshal.FinalReleaseComObject(link);}
        return String.Equals(path.ToString(),Controller,StringComparison.OrdinalIgnoreCase)&&
            args.ToString()==(manage?"--manager":"--launch");
    }
    static void RemoveShortcut(bool desktop,bool manage){
        try{
            var folder=ShortcutFolder(desktop);
            foreach(var name in manage?new[]{"Zed Typst Manager.lnk"}:new[]{"Vez.lnk","Zed Typst.lnk"}){
                var file=Path.Combine(folder,name);
                if(OwnsShortcut(file,manage))File.Delete(file);
            }
        }catch(Exception e){WriteLog("Shortcut kept: "+e.Message);}
    }

    // Only manifests pinned in state.json can authorize removal. Never recurse
    // through an install folder: it can also contain the user's own documents.
    sealed class Removal {
        readonly Dictionary<string,string> files=new Dictionary<string,string>(StringComparer.OrdinalIgnoreCase);
        readonly HashSet<string> folders=new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        internal bool Kept;
        // A scanner or shell can briefly retain a read handle after launch.
        // Only retry Windows sharing/lock violations, never permission or
        // integrity failures. No files or integration state change in this pass.
        internal static void CheckExclusive(string path){
            for(int attempt=0;;attempt++){
                if(attempt!=0)PlainPath(path);
                try{
                    using(File.Open(path,FileMode.Open,FileAccess.ReadWrite,FileShare.None)){}
                    return;
                }catch(IOException e){
                    int reason=e.HResult&0xffff;
                    if(reason!=32&&reason!=33)throw;
                    if(attempt>=5){
                        WriteLog("Uninstall busy: "+Path.GetFileName(path)+" ("+reason+")");
                        throw new IOException(I18n.T("Vez を終了してからやり直してください。","Close Vez and try again."),e);
                    }
                    System.Threading.Thread.Sleep(50<<attempt);
                }
            }
        }
        internal void Add(string path,string hash){
            PlainPath(path);
            if(!File.Exists(path))return;
            if(Feed.Hash(path)!=hash){Kept=true;return;}
            if(files.ContainsKey(path))return;
            if(Path.GetFileName(path)!=Feed.Program||!Identity(Controller).Equals(Identity(path))){
                CheckExclusive(path);
            }
            files.Add(path,hash);
            for(string d=Path.GetDirectoryName(path);d!=null&&!d.Equals(InstallDir,StringComparison.OrdinalIgnoreCase);d=Path.GetDirectoryName(d))
                folders.Add(d);
        }
        internal void AddSlot(Slot slot){
            if(slot==null)return;
            string dir=slot.PathName(),index=Path.Combine(dir,"package.json");
            PlainPath(index);
            if(!File.Exists(index)||Feed.Hash(index)!=slot.index){Kept=true;return;}
            var p=Feed.Read<Package>(index);
            if(p.tag!=slot.tag||p.files[Feed.Program]!=slot.manager)throw new IOException(Changed);
            foreach(var entry in p.files)Add(Feed.SafeFile(dir,entry.Key),entry.Value);
            Add(index,slot.index);
            string server=ServerPath(InstallDir);
            if(!files.ContainsKey(server))Add(server,p.files["runtime/tinymist.exe"]);
        }
        internal void DeleteFiles(){
            foreach(var pair in files){
                PlainPath(pair.Key);
                if(Feed.Hash(pair.Key)!=pair.Value)throw new IOException(Changed);
                if(Path.GetFileName(pair.Key)==Feed.Program&&Identity(Controller).Equals(Identity(pair.Key)))RemoveController(pair.Key,pair.Value);
                else File.Delete(pair.Key);
            }
            foreach(var d in folders.OrderByDescending(p=>p.Length)){
                PlainPath(d);
                if(Directory.Exists(d)&&!Directory.EnumerateFileSystemEntries(d).Any())Directory.Delete(d);
            }
        }
    }

    // Windows may keep the running EXE mapped until exit. Give that one file
    // a unique name, so delayed cleanup can never touch a new installation.
    static void RemoveController(string path,string hash){
        try{File.Delete(path);return;}
        catch(UnauthorizedAccessException){}
        catch(IOException){}
        string retired=Path.Combine(InstallDir,".manager-"+hash+"-"+Guid.NewGuid().ToString("N")+".retired");
        File.Move(path,retired);
        try{
            // A parent running PowerShell 7 can pass a module path that does
            // not work in Windows PowerShell. Use only Framework primitives.
            const string command="try{[void][Diagnostics.Process]::GetProcessById([int]$env:ZTM_PARENT).WaitForExit(30000)}catch{};"+
                "$p=$env:ZTM_RETIRED;$sha=[Security.Cryptography.SHA256]::Create();"+
                "for($i=0;$i -lt 20;$i++){try{"+
                "if([IO.File]::GetAttributes($p) -band [IO.FileAttributes]::ReparsePoint){exit 1};"+
                "$f=[IO.File]::OpenRead($p);try{$hash=[BitConverter]::ToString($sha.ComputeHash($f))}finally{$f.Dispose()};"+
                "if($hash.Replace('-','') -ne $env:ZTM_HASH){exit 1};"+
                "[IO.File]::Delete($p);exit 0}catch{[Threading.Thread]::Sleep(250)}};exit 1";
            var ps=Path.Combine(Environment.SystemDirectory,@"WindowsPowerShell\v1.0\powershell.exe");
            var start=new ProcessStartInfo(ps,"-NoLogo -NoProfile -NonInteractive -Command \""+command+"\""){
                UseShellExecute=false,CreateNoWindow=true,WorkingDirectory=Environment.SystemDirectory};
            start.EnvironmentVariables["ZTM_PARENT"]=Process.GetCurrentProcess().Id.ToString();
            start.EnvironmentVariables["ZTM_RETIRED"]=retired;
            start.EnvironmentVariables["ZTM_HASH"]=hash;
            using(var child=Process.Start(start)){if(child==null)throw new IOException(Changed);}
        }catch{File.Move(retired,path);throw;}
    }

    static int Uninstall(Selection s){
        if(s.current==null)throw new IOException(I18n.T("インストール情報がありません。Setup で修復してください。","Missing installation records. Run Setup to repair."));
#if TEST
        if(Environment.GetEnvironmentVariable("ZTM_TEST_UNINSTALL")!="confirm")return 0;
#else
            string question=Integrated?I18n.T("公式 Zed に戻し、Vez を削除しますか？","Restore official Zed and uninstall Vez?"):
            I18n.T("Vez を削除しますか？","Uninstall Vez?");
        if(MessageBox.Show(question+"\n\n"+I18n.T("原稿、設定、拡張機能は残ります。","Your documents, settings and extensions will be kept."),
            "Vez",MessageBoxButtons.OKCancel,MessageBoxIcon.Warning,MessageBoxDefaultButton.Button2)!=DialogResult.OK)return 0;
#endif
        PlainPath(Root);
        PlainPath(Controller);
        if(Feed.Hash(Controller)!=s.current.manager)throw new IOException(Changed);
        var plan=new Removal();
        plan.AddSlot(s.current);
        plan.AddSlot(s.previous);
        string console=Path.Combine(Root,"console.json");
        if(File.Exists(console)){
            PlainPath(console);
            var record=Feed.Read<Dictionary<string,string>>(console);
            if(record["path"]==ShellPath)plan.Add(ShellPath,record["hash"]);
        }
        foreach(var name in new[]{"editor.ico","manager.ico"}){
            using(var source=typeof(Manager).Assembly.GetManifestResourceStream(name))
            using(var sha=SHA256.Create())
                plan.Add(Path.Combine(InstallDir,name),BitConverter.ToString(sha.ComputeHash(source)).Replace("-","").ToLowerInvariant());
        }
        if(Integrated&&!RestoreOfficial())return 0;
        RemoveExplorerMenu();
        Save(LastInstall,InstallDir);
        plan.DeleteFiles();
        RemoveShortcut(true,false);
        RemoveShortcut(false,false);
        RemoveShortcut(false,true);
        if(File.Exists(Launcher)&&Identity(Controller).Equals(Identity(Launcher)))RemoveController(Launcher,s.current.manager);
        RemoveController(Controller,s.current.manager);
        UnregisterApp();
        foreach(var file in new[]{"state.json","state.json.bak","console.json","shortcuts-v1","shortcuts-v2","shortcuts-vez","progress.json","checked","pending"})
            File.Delete(Path.Combine(Root,file));
        if(plan.Kept)WriteLog("Uninstall: kept modified or unverified files.");
        return 0;
    }
}
