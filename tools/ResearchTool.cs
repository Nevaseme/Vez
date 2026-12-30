// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Security.Cryptography;
using System.Threading;
using System.Threading.Tasks;

namespace TypstTools {
    internal sealed class ToolPackage {
        internal readonly string Url,Sha;
        internal readonly int Size;
        internal ToolPackage(string url,int size,string sha){Url=url;Size=size;Sha=sha;}
        internal static HttpClient Client(){
            ServicePointManager.SecurityProtocol|=SecurityProtocolType.Tls12;
            return new HttpClient(new HttpClientHandler{AllowAutoRedirect=false,UseCookies=false});
        }
        internal async Task Download(string file,CancellationToken cancel){
            using(var client=Client())
            using(var response=await client.GetAsync(Url,HttpCompletionOption.ResponseHeadersRead,cancel).ConfigureAwait(false)){
                response.EnsureSuccessStatusCode();
                using(var input=await response.Content.ReadAsStreamAsync().ConfigureAwait(false))
                using(var output=new FileStream(file,FileMode.CreateNew,FileAccess.Write,FileShare.None))
                using(cancel.Register(()=>input.Dispose())){
                    var bytes=new byte[81920];
                    int n;
                    while((n=await input.ReadAsync(bytes,0,bytes.Length,cancel).ConfigureAwait(false))>0){
                        Program.Check(output.Length+n<=Size,"Unexpected download size.");
                        output.Write(bytes,0,n);
                    }
                }
            }
        }
    }

    // Each tool owns its own immutable, versioned runtime. No global Python,
    // package manager, workspace settings or shared environment is modified.
    internal sealed class ResearchTool {
        readonly string home,id,version,worker;
        readonly ToolPackage[] packages;
        internal string Folder {get{return Path.Combine(home,version);}}
        const string Inventory=".vez-files";
        internal ResearchTool(string name,string release,string script,params ToolPackage[] assets){
            id=name;version=release;worker=script;packages=assets;
#if TEST
            string parent=Environment.GetEnvironmentVariable("ZTM_TEST_ROOT");
#else
            string parent=Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
#endif
            home=Path.Combine(parent,"Vez","Research",id);
        }
        internal bool Installed {get{return File.Exists(Path.Combine(Folder,Inventory))&&(worker==null||File.Exists(Path.Combine(Folder,"python.exe")));}}
        internal bool AnyVersion {get{return Directory.Exists(home)&&Versions().Any();}}
        IEnumerable<string> Versions(){
            return Directory.EnumerateDirectories(home).Where(d=>Path.GetFileName(d).StartsWith("v-",StringComparison.Ordinal)
                &&File.Exists(Path.Combine(d,Inventory)));
        }
        internal static string Resource(string name){
            using(var r=new StreamReader(typeof(ResearchTool).Assembly.GetManifestResourceStream(name),Program.Utf8))
                return r.ReadToEnd();
        }
        static string Digest(string file){
            using(var sha=SHA256.Create())
            using(var stream=File.OpenRead(file))return BitConverter.ToString(sha.ComputeHash(stream)).Replace("-","").ToLowerInvariant();
        }
        static string Child(string root,string relative){
            Program.Check(!Path.IsPathRooted(relative)&&!relative.Contains(":")&&!relative.Contains("\\")&&
                relative.Split('/').All(p=>p.Length>0&&p!="."&&!p.EndsWith(".")&&!p.EndsWith(" ")),"Invalid package entry.");
            string file=Path.GetFullPath(Path.Combine(root,relative));
            Program.CheckPath(root,file);
            return file;
        }
        static void Extract(ToolPackage asset,string zip,string dest,StreamWriter inventory,CancellationToken cancel){
            Program.Check(new FileInfo(zip).Length==asset.Size&&Digest(zip)==asset.Sha,"SHA-256 mismatch.");
            using(var file=File.OpenRead(zip))
            using(var archive=new ZipArchive(file,ZipArchiveMode.Read)){
                foreach(var entry in archive.Entries){
                    cancel.ThrowIfCancellationRequested();
                    if(entry.FullName.EndsWith("/"))continue;
                    var path=Child(dest,entry.FullName);
                    Directory.CreateDirectory(Path.GetDirectoryName(path));
                    using(var input=entry.Open())
                    using(var output=new FileStream(path,FileMode.CreateNew,FileAccess.Write,FileShare.None))
                        input.CopyTo(output);
                    inventory.WriteLine(Digest(path)+" "+entry.FullName);
                }
            }
        }
        // One non-blocking lease for install, removal or a calculation, including
        // when multiple Vez windows are open. Never hold it while a dialog is idle.
        FileStream Lease(){
            string parent=Directory.GetParent(home).Parent.Parent.FullName;
            Program.CheckPath(parent,home);
            Directory.CreateDirectory(home);
            Program.CheckPath(parent,home);
            return new FileStream(Path.Combine(home,".lock"),FileMode.CreateNew,FileAccess.Write,FileShare.None,1,FileOptions.DeleteOnClose);
        }
        internal void Install(Func<ToolPackage,string,CancellationToken,Task> fetch,Action<int> progress,
                              string probe,CancellationToken cancel){
            using(var lease=Lease()){
                if(Installed)return;
                var stage=Path.Combine(home,".stage-"+Guid.NewGuid().ToString("N"));
                Directory.CreateDirectory(stage);
                try{
                    var dest=Directory.CreateDirectory(Path.Combine(stage,"payload")).FullName;
                    string zip=Path.Combine(stage,"asset.zip");
                    using(var manifest=new StreamWriter(Path.Combine(dest,Inventory),false,Program.Utf8)){
                        manifest.WriteLine(id+"/"+version);
                        for(int i=0;i<packages.Length;i++){
                            cancel.ThrowIfCancellationRequested();
                            progress(i+1);
                            fetch(packages[i],zip,cancel).GetAwaiter().GetResult();
                            Extract(packages[i],zip,dest,manifest,cancel);
                            File.Delete(zip);
                        }
                    }
                    if(worker!=null)Run(dest,probe,cancel);
                    cancel.ThrowIfCancellationRequested();
                    Directory.Move(dest,Folder);
                }finally{Directory.Delete(stage,true);}
            }
        }
        internal void Remove(bool obsoleteOnly=false,HashSet<string> keep=null){
            using(var lease=Lease()){
                foreach(var dir in Versions().ToList()){
                    if((obsoleteOnly&&dir==Folder)||(keep!=null&&keep.Contains(id+"/"+Path.GetFileName(dir))))continue;
                    Program.CheckPath(home,dir);
                    string file=Child(dir,Inventory);
                    var rows=File.ReadAllLines(file,Program.Utf8);
                    Program.Check(rows.Length>1&&rows[0]==id+"/"+Path.GetFileName(dir),"Unknown installation.");
                    var owned=new List<string>();
                    var dirs=new HashSet<string>();
                    foreach(string row in rows.Skip(1)){
                        string path=Child(dir,row.Substring(65));
                        if(!File.Exists(path))continue;
                        Program.Check(Digest(path)==row.Substring(0,64),"Modified file. Removal stopped.");
                        owned.Add(path);
                        for(string d=Path.GetDirectoryName(path);d!=dir;d=Path.GetDirectoryName(d))dirs.Add(d);
                    }
                    foreach(var path in owned)File.Delete(path);
                    File.Delete(file);
                    foreach(var d in dirs.OrderByDescending(p=>p.Length))
                        if(!Directory.EnumerateFileSystemEntries(d).Any())Directory.Delete(d);
                    if(!Directory.EnumerateFileSystemEntries(dir).Any())Directory.Delete(dir);
                }
                cached=null;last=null;
            }
        }
        string cached,last;
        internal string Evaluate(string request,CancellationToken cancel){
            cancel.ThrowIfCancellationRequested();
            using(var lease=Lease()){
                Program.Check(Installed,"Missing tool files.");
                if(last==request)return cached;
                cached=Run(Folder,request,cancel);
                last=request;
                return cached;
            }
        }
        string Run(string folder,string request,CancellationToken cancel){
            return RunPython(folder,Resource(worker),request,cancel);
        }
        internal string RunPython(string folder,string code,string request,CancellationToken cancel){
            var exe=Path.Combine(folder,"python.exe");
            Program.CheckPath(home,exe);
            cancel.ThrowIfCancellationRequested();
            var psi=new ProcessStartInfo(exe,"-I -B -X utf8 -c "+Program.QuoteArg(code)){
                CreateNoWindow=true,UseShellExecute=false,WorkingDirectory=folder,
                RedirectStandardInput=true,RedirectStandardOutput=true,RedirectStandardError=true
            };
            psi.EnvironmentVariables["PATH"]=folder+";"+Environment.SystemDirectory;
            psi.EnvironmentVariables["OPENBLAS_NUM_THREADS"]="1";
            psi.EnvironmentVariables["OMP_NUM_THREADS"]="1";
            psi.EnvironmentVariables.Remove("GV_FILE_PATH");
            psi.EnvironmentVariables.Remove("GVBINDIR");
            psi.EnvironmentVariables["HDF5_PLUGIN_PRELOAD"]="::";
            using(var child=Process.Start(psi))
            using(cancel.Register(()=>{try{if(!child.HasExited)child.Kill();}catch(InvalidOperationException){}catch(System.ComponentModel.Win32Exception){}})){
                var result=child.StandardOutput.ReadToEndAsync();
                var errors=child.StandardError.ReadToEndAsync();
                var write=Task.Run(()=>{
                    child.StandardInput.WriteLine(request);
                    child.StandardInput.Close();
                });
                // Only poll while a calculation is running. Reject oversized
                // requests instead of letting a large expansion exhaust the PC.
                var elapsed=Stopwatch.StartNew();
                while(!child.WaitForExit(200)){
                    child.Refresh();
                    if(child.HasExited)break;
                    bool over=child.PrivateMemorySize64>512L*1024*1024;
                    if(over||elapsed.ElapsedMilliseconds>25000){
                        if(!child.HasExited)child.Kill();
                        child.WaitForExit();
                        if(over)throw new InvalidDataException("Calculation exceeded 512 MiB.");
                        throw new TimeoutException();
                    }
                }
                if(child.ExitCode==0)write.GetAwaiter().GetResult();
                else if(write.IsFaulted)write.Exception.Handle(e=>e is IOException);
                cancel.ThrowIfCancellationRequested();
                Program.Check(child.ExitCode==0&&result.Result.Length<4*1024*1024,
                    id+": "+errors.Result.Trim().Split('\n').Last());
                return result.Result;
            }
        }
    }
}
