// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Web.Script.Serialization;

// Installation and recovery of the launcher, console entry and shortcuts.
internal static partial class Manager {
    static string Controller {get{return Path.Combine(InstallDir,Feed.Program);}}
    // An NTFS alias exposes Vez.exe without a duplicate updater or a PATH edit.
    // Old shortcuts and rollback builds still call the original controller name.
    static string Launcher {get{return Path.Combine(InstallDir,"Vez.exe");}}
    static void LinkLauncher(Slot current,string old=null){
        try{
            if(!File.Exists(Controller)||Feed.Hash(Controller)!=current.manager)return;
            if(File.Exists(Launcher)){
                PlainPath(Launcher);
                if(Identity(Controller).Equals(Identity(Launcher)))return;
                string linked=Feed.Hash(Launcher);
                if(linked!=old&&linked!=current.manager)return;
                RemoveController(Launcher,linked);
            }
            if(!CreateHardLink(Launcher,Controller,IntPtr.Zero))WriteLog("Vez link: "+Marshal.GetLastWin32Error());
        }catch(Exception e){WriteLog("Vez link: "+e.Message);}
    }
    // 2.x used its four-part PE version. Vez stores the user-facing version
    // in VERSIONINFO, with the update generation prefixed only in state.json.
    static Version ReadControllerVersion(string path){
        if((File.GetAttributes(path)&FileAttributes.ReparsePoint)!=0)throw new IOException(Changed);
        var info=FileVersionInfo.GetVersionInfo(path);
        if(!String.Equals(info.OriginalFilename,Feed.Program,StringComparison.OrdinalIgnoreCase))
            throw new IOException(Changed);
        var file=new Version(info.FileMajorPart,info.FileMinorPart,info.FileBuildPart,info.FilePrivatePart);
        if(info.ProductName=="Zed Typst"&&file.Major==2)return file;
        if(info.ProductName=="Vez"&&file.Revision==0&&info.ProductVersion==file.ToString(3))
            return new Version(3,file.Major,file.Minor,file.Build);
        throw new IOException(Changed);
    }
    static Version SlotVersion(string dir){
        return ReadControllerVersion(Path.Combine(dir,Feed.Program));
    }
    static Version ControllerVersion(Slot slot){
        return String.IsNullOrEmpty(slot.managerVersion)?SlotVersion(slot.PathName()):new Version(slot.managerVersion);
    }
    static string ControllerEntry(Slot slot){
        var dir=slot.PathName();
        var index=Path.Combine(dir,"package.json");
        foreach(string path in new[]{InstallDir,Path.GetDirectoryName(dir),dir,index})
            if((File.GetAttributes(path)&FileAttributes.ReparsePoint)!=0)throw new IOException(Changed);
        if(Feed.Hash(index)!=slot.index)throw new IOException(Changed);
        var p=Feed.Read<Package>(index);
        if(p.tag!=slot.tag||p.files[Feed.Program]!=slot.manager)throw new IOException(Changed);
        return Path.Combine(dir,Feed.Program);
    }
    static string CheckedController(Slot slot){
        var path=ControllerEntry(slot);
        if((File.GetAttributes(path)&FileAttributes.ReparsePoint)!=0||Feed.Hash(path)!=slot.manager)throw new IOException(Changed);
        return path;
    }
    // Before Setup, downloaded Managers delegated both UI and worker commands
    // to versions/<current>/Zed-Typst-Manager.exe after checking its SHA-256.
    // Only those installations lack installDir. Keep the old lookup path as a
    // second name for the installed file, never a second copy or a redirect
    // in Downloads. Rollback can change the editor independently of current.
    static bool LegacyLauncher(Selection s){
        return String.IsNullOrEmpty(s.installDir)&&InstallDir==Root;
    }
    [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)]
    static extern bool CreateHardLink(string link,string existing,IntPtr reserved);
    [StructLayout(LayoutKind.Sequential)]
    struct FileId {public ulong volume,low,high;}
    [DllImport("kernel32.dll",SetLastError=true)]
    static extern bool GetFileInformationByHandleEx(Microsoft.Win32.SafeHandles.SafeFileHandle handle,
        int infoClass,out FileId info,int size);
    static FileId Identity(string path){
        using(var file=File.Open(path,FileMode.Open,FileAccess.Read,FileShare.Read|FileShare.Delete)){
            FileId id;
            const int FileIdInfo=18;
            if(!GetFileInformationByHandleEx(file.SafeFileHandle,FileIdInfo,out id,Marshal.SizeOf(typeof(FileId))))
                throw new IOException("Cannot identify Manager file");
            return id;
        }
    }
    static void LinkLegacyLauncher(Slot current){
        var path=ControllerEntry(current);
        if(File.Exists(path)){
            CheckedController(current);
            if(Identity(Controller).Equals(Identity(path)))return;
            File.Delete(path);
        }
        if(!CreateHardLink(path,Controller,IntPtr.Zero))
            WriteLog("Legacy Manager link unavailable: "+Marshal.GetLastWin32Error());
    }
    static bool CleanControllers(Selection s){
        bool done=true;
        if(s.current==null||!File.Exists(Controller)||(File.GetAttributes(Controller)&FileAttributes.ReparsePoint)!=0||
           Feed.Hash(Controller)!=s.current.manager)return true;
        foreach(var slot in new[]{s.current,s.previous}){
            if(slot==null||String.IsNullOrEmpty(slot.managerVersion))continue;
            try{
                if(slot==s.current&&LegacyLauncher(s))LinkLegacyLauncher(slot);
                else if(File.Exists(Path.Combine(slot.PathName(),Feed.Program)))File.Delete(CheckedController(slot));
            }
            catch(IOException){done=false;}
            catch(UnauthorizedAccessException){done=false;}
        }
        foreach(string file in Directory.EnumerateFiles(InstallDir,".manager-*.retired")){
            var match=Regex.Match(Path.GetFileName(file),@"\A\.manager-([a-f0-9]{64})-[a-f0-9]{32}\.retired\z");
            if(!match.Success)continue;
            try{
                if((File.GetAttributes(file)&FileAttributes.ReparsePoint)==0&&Feed.Hash(file)==match.Groups[1].Value)File.Delete(file);
            }catch(IOException){done=false;}
            catch(UnauthorizedAccessException){done=false;}
        }
        return done;
    }
    static bool retryCleanup;
    static void Tidy(Selection s){
        try{retryCleanup=!CleanControllers(s);}
        catch(Exception e){WriteLog("Manager cleanup deferred: "+e.Message);}
    }
    // Keep the controller selected by the newest release, independently of
    // which editor is active. Save the state before removing verified copies.
    static void CommitManager(Selection s,string download=null){
        var slot=s.current;
        string old=File.Exists(Controller)?Feed.Hash(Controller):null;
        foreach(var entry in new[]{slot,s.previous}){
            if(entry==null||!String.IsNullOrEmpty(entry.managerVersion))continue;
            try{
                var source=old==entry.manager?Controller:download!=null&&entry==slot?download:CheckedController(entry);
                entry.managerVersion=ReadControllerVersion(source).ToString();
            }
            catch(Exception){if(entry==slot)throw;}
        }
        string backup=null;
        bool changed=old!=slot.manager;
        if(changed){
            string source=download??CheckedController(slot);
            if(Feed.Hash(source)!=slot.manager)throw new IOException(Changed);
            string temp=Controller+"."+Guid.NewGuid().ToString("N")+".tmp";
            try{
                File.Copy(source,temp);
                if(Feed.Hash(temp)!=slot.manager)throw new IOException(Changed);
                if(old==null)File.Move(temp,Controller);
                else{
                    ReadControllerVersion(Controller);
                    backup=Path.Combine(InstallDir,".manager-"+old+"-"+Guid.NewGuid().ToString("N")+".retired");
                    File.Replace(temp,Controller,backup);
                }
            }finally{if(File.Exists(temp))File.Delete(temp);}
        }
        try{Save("state.json",s);}
        catch{
            if(backup!=null)File.Replace(backup,Controller,null);
            else if(changed&&File.Exists(Controller)&&Feed.Hash(Controller)==slot.manager)File.Delete(Controller);
            throw;
        }
        if(changed)LinkLauncher(slot,old??(s.previous==null?null:s.previous.manager));
        RegisterApp(s);
        Tidy(s);
    }
    static readonly Version FirstManager=new Version(2,0,0,0);
    static bool RestoreManager(Selection s){
        var slot=s.current;
        if(File.Exists(Path.Combine(slot.PathName(),Feed.Program))){
            // Pre-2.5 Managers still require their original package layout.
            var version=SlotVersion(slot.PathName());
            if(version==FirstManager){CheckedController(slot);return false;}
            if(version<new Version(2,5,0,0))CopyMissing(CheckedController(slot),Controller);
            else CommitManager(s);
        }
        else{
            var release=Feed.ByTag(slot.tag);
            var asset=release.assets.Single(a=>a.name==Feed.Program);
            if(asset.digest!="sha256:"+slot.manager)throw new IOException(Changed);
            string temp=Controller+"."+Guid.NewGuid().ToString("N")+".download";
            try{
                Feed.Download(asset,temp);
                CommitManager(s,temp);
            }finally{if(File.Exists(temp))File.Delete(temp);}
        }
        EnsureShortcuts();
        Progress(I18n.T("起動用ファイルを復元しました。","Launcher restored."),100);
        return true;
    }
    static string ShortcutFolder(bool desktop){
#if TEST
        return Directory.CreateDirectory(Path.Combine(Root,desktop?"Desktop":"Programs")).FullName;
#else
        string folder=Environment.GetFolderPath(desktop?Environment.SpecialFolder.DesktopDirectory:Environment.SpecialFolder.Programs);
        if(String.IsNullOrEmpty(folder))throw new DirectoryNotFoundException(I18n.T("ショートカットの保存先が見つかりません。","Shortcut folder not found."));
        return folder;
#endif
    }
    // WScript.Shell can reject target names outside the system ANSI code page.
    // Keep the IShellLinkW vtable in shobjidl_core.h order, including unused entries.
    [ComImport, Guid("000214F9-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IShellLinkW {
        void GetPath([Out,MarshalAs(UnmanagedType.LPWStr)] StringBuilder value,int length,IntPtr data,uint flags);
        void GetIDList(out IntPtr value);
        void SetIDList(IntPtr value);
        void GetDescription([Out,MarshalAs(UnmanagedType.LPWStr)] StringBuilder value,int length);
        void SetDescription([MarshalAs(UnmanagedType.LPWStr)] string value);
        void GetWorkingDirectory([Out,MarshalAs(UnmanagedType.LPWStr)] StringBuilder value,int length);
        void SetWorkingDirectory([MarshalAs(UnmanagedType.LPWStr)] string value);
        void GetArguments([Out,MarshalAs(UnmanagedType.LPWStr)] StringBuilder value,int length);
        void SetArguments([MarshalAs(UnmanagedType.LPWStr)] string value);
        void GetHotkey(out ushort key);
        void SetHotkey(ushort key);
        void GetShowCmd(out int value);
        void SetShowCmd(int value);
        void GetIconLocation([Out,MarshalAs(UnmanagedType.LPWStr)] StringBuilder value,int length,out int index);
        void SetIconLocation([MarshalAs(UnmanagedType.LPWStr)] string path,int index);
        void SetRelativePath([MarshalAs(UnmanagedType.LPWStr)] string path,uint reserved);
        void Resolve(IntPtr parent,uint flags);
        void SetPath([MarshalAs(UnmanagedType.LPWStr)] string path);
    }
    static void CreateShortcut(bool desktop,bool automatic){
        string linkPath=Path.Combine(ShortcutFolder(desktop),"Vez.lnk");
        if(File.Exists(linkPath)){
            if(automatic)return;
            throw new IOException(I18n.T("同名のショートカットが既にあります。","A shortcut with this name already exists."));
        }
        const string resource="editor.ico";
        string icon=Path.Combine(InstallDir,resource);
        if(!File.Exists(icon)){
            using(var source=typeof(Manager).Assembly.GetManifestResourceStream(resource))
            using(var file=new FileStream(icon,FileMode.CreateNew,FileAccess.Write))source.CopyTo(file);
        }
        var link=(IShellLinkW)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("00021401-0000-0000-C000-000000000046")));
        try{
            link.SetPath(Path.Combine(InstallDir,Feed.Program));
            link.SetArguments("--launch");
            link.SetWorkingDirectory(InstallDir);
            link.SetIconLocation(icon,0);
            link.SetDescription(I18n.T("エディタを直接起動","Open the editor"));
            ((System.Runtime.InteropServices.ComTypes.IPersistFile)link).Save(linkPath,true);
        }finally{Marshal.FinalReleaseComObject(link);}
    }
    static void Shortcut(){CreateShortcut(true,false);}
    static string ShellPath {get{return Path.Combine(InstallDir,"bin","vez.exe");}}
    sealed class ConsoleRecord {
        public string path {get;set;}
        public string hash {get;set;}
        public string native {get;set;}
    }
    static void ConsoleLauncher(){
        string bin=Path.GetDirectoryName(ShellPath);
        string record=Path.Combine(Root,"console.json");
        ConsoleRecord previous=null;
        if(File.Exists(ShellPath)){
            // Unrecognized and user-modified launchers belong to the user.
            if(!File.Exists(record))return;
            PlainPath(record);
            previous=Feed.Read<ConsoleRecord>(record);
            if(previous==null||previous.path!=ShellPath||!String.IsNullOrEmpty(previous.native))return;
            PlainPath(ShellPath);
            if(Feed.Hash(ShellPath)!=previous.hash)return;
        }
        PlainPath(bin);
        Directory.CreateDirectory(bin);
        string tmp=Path.Combine(bin,Guid.NewGuid().ToString("N")+".tmp");
        string backup=tmp+".previous";
        try{
            using(var exe=Assembly.GetExecutingAssembly().GetManifestResourceStream("vez.exe"))
            using(var output=new FileStream(tmp,FileMode.CreateNew,FileAccess.Write))exe.CopyTo(output);
            string hash=Feed.Hash(tmp);
            if(previous==null)File.Move(tmp,ShellPath);
            else File.Replace(tmp,ShellPath,backup);
            try{
                if(previous!=null&&Feed.Hash(backup)!=previous.hash)throw new IOException(Changed);
                Save("console.json",new ConsoleRecord{path=ShellPath,hash=hash,native="1"});
            }catch{
                if(Feed.Hash(ShellPath)==hash){
                    if(previous!=null)File.Replace(backup,ShellPath,null);
                    else File.Delete(ShellPath);
                }
                throw;
            }
            if(previous!=null)File.Delete(backup);
        }finally{if(File.Exists(tmp))File.Delete(tmp);}
    }
    static string QuoteArgument(string value){
        if(!value.Contains("\"")&&!value.EndsWith("\\"))return "\""+value+"\"";
        // Escape quotes and double only backslashes that precede a quote
        // or the closing delimiter. No command interpreter is involved.
        return "\""+System.Text.RegularExpressions.Regex.Replace(value,@"(\\*)(""|\z)",
            m=>m.Groups[1].Value+m.Groups[1].Value+(m.Groups[2].Value==""?"":"\\\""))+"\"";
    }
    static int ForwardConsole(string[] args){
        try{return RunCli(args);}
        catch(Exception e){
            string message=e.GetBaseException().Message;
            if(args.Contains("--json")){
                var diagnostic=new {severity="error",message,file=(string)null,line=(int?)null,column=(int?)null,page=(int?)null};
                var report=new JavaScriptSerializer().Serialize(new {
                    command=args.FirstOrDefault(),ok=false,file=(string)null,result=(object)null,diagnostics=new[]{diagnostic}
                });
                byte[] data=Encoding.UTF8.GetBytes(report+"\n");
                using(var output=Console.OpenStandardOutput())output.Write(data,0,data.Length);
            }else Console.Error.WriteLine(message);
            return 1;
        }
    }
    // Existing installations may still have the original managed console
    // bootstrap, which calls this public entry point by name.
    public static int RunCli(string[] args){
        var s=State();
        var active=s.Active();
        if(active==null||!String.Equals(Path.GetFullPath(Assembly.GetExecutingAssembly().Location),Controller,StringComparison.OrdinalIgnoreCase))
            throw new IOException("Run Vez Setup to repair the installation.");
        var version=ControllerVersion(active);
        if(version<new Version(3,0,2,6))throw new IOException("Update the active version of Vez to use the CLI.");
        string editor=null,profile=null;
        if(s.tabs&&args.Length>0&&(args[0]=="open"||args[0]=="preview"||args[0]=="capabilities")){
            editor=Integrated?InstallPath:Path.Combine(active.PathName(),Feed.Editor);
            profile=Integrated?ProfilePath(ReadIntegration()):Data;
        }
        if(version>=new Version(3,0,3,13)){
            var exe=Path.Combine(active.PathName(),@"app\vez.exe");
            PlainPath(exe);
            if(!File.Exists(exe))throw new IOException("Repair Vez to restore the CLI.");
            // Preserve the calling directory, console streams and exit code. No shell.
            var start=new ProcessStartInfo(exe,String.Join(" ",args.Select(QuoteArgument))){UseShellExecute=false};
            start.EnvironmentVariables["VEZ_MANAGED_VERSION"]=DisplayVersion(version);
            start.EnvironmentVariables.Remove("VEZ_MANAGED_EDITOR");
            start.EnvironmentVariables.Remove("VEZ_MANAGED_PROFILE");
            if(editor!=null){
                start.EnvironmentVariables["VEZ_MANAGED_EDITOR"]=editor;
                start.EnvironmentVariables["VEZ_MANAGED_PROFILE"]=profile;
            }
            using(var child=Process.Start(start)){
                child.WaitForExit();
                return child.ExitCode;
            }
        }
        // Rollback can select a slot predating the common Rust CLI.
        var tool=Path.Combine(active.PathName(),@"app\TypstTools.exe");
        PlainPath(tool);
        var cli=Assembly.LoadFrom(tool).GetType("TypstTools.VezCli",true);
        return (int)cli.GetMethod("Run").Invoke(null,new object[]{args,DisplayVersion(version),editor,profile});
    }
    static void EnsureShortcuts(){
        try{ConsoleLauncher();}
        catch(Exception e){WriteLog("CLI: "+e.Message);}
        // Retire only a link we own. A replacement install previously had
        // just the Manager link. Preserve access after restoring stock Zed.
        RemoveShortcut(false,true);
        string marker=Path.Combine(Root,"shortcuts-v1");
        string migration=Path.Combine(Root,"shortcuts-vez");
        bool first=!File.Exists(marker);
        if(!first&&File.Exists(migration))return;
        try{
            if(!first){
                MigrateShortcut(false);
                MigrateShortcut(true);
                RefreshExplorerLabel();
                if(!File.Exists(Launcher))LinkLauncher(State().current);
            }
            if(first&&!Integrated)CreateShortcut(true,true);
            if(first||Integrated&&!File.Exists(Path.Combine(Root,"shortcuts-v2")))CreateShortcut(false,true);
            if(first)File.WriteAllText(marker,"");
            File.WriteAllText(migration,"");
        }catch(Exception e){WriteLog("Shortcuts: "+e.Message);}
    }
}
