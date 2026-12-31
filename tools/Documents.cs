// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Diagnostics;

namespace TypstTools {
    internal static class Documents {
        static void Saved(Writing w){
            Program.Check(!w.dirty&&(w.dirtyFiles==null||w.dirtyFiles.Length==0),"Save your open project files before exporting or presenting.");
        }
        internal static void Present(Writing w){
            Saved(w);
            string file=Manuscript.Compile(w.main??w.file,w.root,false);
            using(var view=new Reader(file,true))view.ShowDialog();
        }
        internal static void Compile(string exe,string args,string dir){
            using(var child=new Process{StartInfo=new ProcessStartInfo(exe,args){
                WorkingDirectory=dir,UseShellExecute=false,CreateNoWindow=true,RedirectStandardError=true,
                RedirectStandardOutput=true,RedirectStandardInput=true}}){
                string first="";
                child.ErrorDataReceived+=(s,e)=>{if(e.Data!=null&&first.Length<700)first+=e.Data+"\n";};
                child.OutputDataReceived+=(s,e)=>{};
                child.Start();child.StandardInput.Close();child.BeginOutputReadLine();child.BeginErrorReadLine();
                if(!child.WaitForExit(120000)){child.Kill();throw new TimeoutException("Compilation took over two minutes.");}
                child.WaitForExit();
                Program.Check(child.ExitCode==0,"Compilation failed.\n"+first);
            }
        }
    }
}
