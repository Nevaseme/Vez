// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;

namespace TypstTools {
    // A component is installed once per pinned digest. A feature manifest
    // references only versions that passed a probe in the isolated interpreter.
    internal sealed class ResearchKit {
        sealed class Part {
            internal readonly ToolPackage Package;
            internal readonly ResearchTool Files;
            internal readonly string Key,Name;
            internal readonly long Expanded;
            internal Part(string line){
                var p=line.Split('\t');
                Name=p[0];
                Package=new ToolPackage(p[1],int.Parse(p[2]),p[3]);
                Expanded=long.Parse(p[4]);
                string id="lib-"+Name,version="v-"+Package.Sha.Substring(0,16);
                Key=id+"/"+version;
                Files=new ResearchTool(id,version,null,Package);
            }
        }
        static readonly Dictionary<string,Part> parts=ResearchTool.Resource("Vez.Research.packages")
            .Split(new[]{'\r','\n'},StringSplitOptions.RemoveEmptyEntries).Select(line=>new Part(line)).ToDictionary(p=>p.Name);
        static readonly string root=Directory.GetParent(parts["python"].Files.Folder).Parent.FullName;
        internal static readonly ResearchKit[] All={
            new ResearchKit("plots","charts","numpy python-calamine pymatio resvg-py","line scatter points bars"),
            new ResearchKit("regression","charts","numpy python-calamine pymatio resvg-py scipy","linear quadratic cubic exponential gaussian"),
            new ResearchKit("algebra","algebra","mpmath13 sympy","differentiate integrate solve simplify expand factor"),
            new ResearchKit("diagrams","diagrams","resvg-py mermaid-rs pygraphviz","mermaid dot"),
            new ResearchKit("crystals","crystals","resvg-py gemmi numpy","cell xrd"),
            new ResearchKit("spectra","spectra","resvg-py numpy jcamp","ir raman nmr")
        };
        internal readonly string Id;
        internal readonly string[] Modes;
        readonly string module,manifest;
        readonly Part[] libs;
        ResearchKit(string id,string script,string list,string modes){
            Id=id;module=script;Modes=modes.Split(' ');
            manifest=Path.Combine(root,id+".vez");
            libs=("python "+list).Split(' ').Select(k=>parts[k]).ToArray();
        }
        static FileStream Lease(){
            string parent=Directory.GetParent(root).Parent.FullName;
            Program.CheckPath(parent,root);
            Directory.CreateDirectory(root);
            return new FileStream(Path.Combine(root,".libraries.lock"),FileMode.CreateNew,FileAccess.Write,FileShare.None,1,FileOptions.DeleteOnClose);
        }
        string[] Read(){
            Program.CheckPath(root,manifest);
            if(!File.Exists(manifest))return new string[0];
            var lines=Writing.Read(manifest,8192).Split('\n');
            Program.Check(lines[0]=="Vez/"+Id&&lines.Length>1,"Unknown tool manifest.");
            return lines.Skip(1).ToArray();
        }
        internal bool AnyVersion {get{return File.Exists(manifest);}}
        internal bool Installed {
            get{return AnyVersion&&Read().SequenceEqual(libs.Select(p=>p.Key))&&libs.All(p=>p.Files.Installed);}
        }
        internal string Size(bool ja){
            var missing=libs.Where(p=>!p.Files.Installed).ToList();
            return String.Format(ja?"取得 {0:0.0} MiB、展開後 {1:0.0} MiB":"Download {0:0.0} MiB, {1:0.0} MiB installed",
                missing.Sum(p=>p.Package.Size)/1048576.0,missing.Sum(p=>p.Expanded)/1048576.0);
        }
        internal string Contents {get{return String.Join(", ",libs.Select(l=>l.Name=="mpmath13"?"mpmath":l.Name));}}
        static void Collect(){
            var keep=new HashSet<string>(All.SelectMany(k=>k.Read()),StringComparer.Ordinal);
            foreach(var lib in parts.Values)
                if(lib.Files.AnyVersion)lib.Files.Remove(false,keep);
        }
        internal void Install(Action<string> progress,CancellationToken cancel,
            Func<ToolPackage,string,CancellationToken,Task> fetch=null){
            using(var lease=Lease()){
                if(Installed)return;
                Read();
                string next=manifest+"-"+Guid.NewGuid().ToString("N");
                try{
                    foreach(var lib in libs){
                        cancel.ThrowIfCancellationRequested();
                        if(lib.Files.Installed)continue;
                        progress(lib.Name);
                        lib.Files.Install(fetch??((a,p,t)=>a.Download(p,t)),i=>{},null,cancel);
                    }
                    progress("✓");
                    var check=Invoke(new Request{mode="probe",data=Id},cancel);
                    Program.Check(check.text==Id,"Component verification failed.");
                    cancel.ThrowIfCancellationRequested();
                    Writing.Create(next,"Vez/"+Id+"\n"+String.Join("\n",libs.Select(p=>p.Key)));
                    if(File.Exists(manifest))File.Replace(next,manifest,null);
                    else File.Move(next,manifest);
                }finally{
                    if(File.Exists(next))File.Delete(next);
                    Collect();
                }
            }
        }
        internal void Remove(){
            using(var lease=Lease()){
                var entries=Read();
                if(entries.Length==0)return;
                // Keep this manifest until every unshared component is removed.
                var keep=new HashSet<string>(All.Where(k=>k!=this).SelectMany(k=>k.Read()));
                foreach(var lib in parts.Values.Where(p=>entries.Any(e=>e.StartsWith("lib-"+p.Name+"/"))))
                    if(lib.Files.AnyVersion)lib.Files.Remove(false,keep);
                File.Delete(manifest);
                cacheKey=null;cached=null;
            }
        }
        internal sealed class Request {
            public string mode,data,ext,sheet,x,y,sigma,xlabel,ylabel,option;
            public string file {get;set;}
        }
        internal sealed class Result {
            public string text {get;set;}
            public string svg {get;set;}
            public string png {get;set;}
            public string math {get;set;}
            public string[][] rows {get;set;}
            internal string Table(){
                Program.Check(rows!=null&&rows.Length>0&&rows[0].Length>0,"Empty table.");
                return "#table(columns: "+rows[0].Length+",\n"+
                    String.Join("\n",rows.Select(row=>"  "+String.Join(", ",row.Select(Program.Literal))+","))+"\n)";
            }
        }
        static string cacheKey;
        static Result cached;
        internal Result Calculate(Request request,CancellationToken cancel){
            using(var lease=Lease()){
                Program.Check(Installed&&Modes.Contains(request.mode),"Tool not installed or unsupported operation.");
                cancel.ThrowIfCancellationRequested();
                return Invoke(request,cancel);
            }
        }
        Result Invoke(Request request,CancellationToken cancel){
            var payload=Writing.Json.Serialize(request);
            string key=Id+Program.Hash(payload);
            if(key==cacheKey)return cached;
            foreach(var lib in libs)Program.CheckPath(root,lib.Files.Folder);
            string paths=Writing.Json.Serialize(libs.Skip(1).Select(lib=>lib.Files.Folder).ToArray());
            string code="import sys, json, base64\nsys.path.extend(json.loads(base64.b64decode('"+
                Convert.ToBase64String(Program.Utf8.GetBytes(paths))+"')))\n"+
                ResearchTool.Resource("Vez.Research.common")+"\n"+ResearchTool.Resource("Vez.Research."+module)+"\nmain()\n";
            var python=parts["python"].Files;
            var output=python.RunPython(python.Folder,code,Convert.ToBase64String(Program.Utf8.GetBytes(payload)),cancel);
            Result result=Writing.Json.Deserialize<Result>(output);
            Program.Check(result!=null&&result.text!=null,"Incomplete calculation.");
            if(request.mode!="probe"){cached=result;cacheKey=key;}
            return result;
        }
    }
}
