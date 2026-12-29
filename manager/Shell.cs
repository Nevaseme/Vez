// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Text;
using System.Web.Script.Serialization;

// Keep a stable console entry point independent of the GUI launcher and of
// the installed version. Resolve the active tools on every invocation.
internal static class Shell {
    static int Main(string[] args){
        try{
            var path=Path.GetFullPath(Path.Combine(AppDomain.CurrentDomain.BaseDirectory,@"..\Zed-Typst-Manager.exe"));
            var owner=Assembly.LoadFrom(path).GetType("Manager",true);
            var run=owner.GetMethod("RunCli",BindingFlags.Static|BindingFlags.Public);
            if(run==null)throw new IOException("Update Vez to use the CLI.");
            return (int)run.Invoke(null,new object[]{args});
        }catch(Exception e){
            Console.OutputEncoding=new UTF8Encoding(false);
            string message=e.GetBaseException().Message;
            if(args.Contains("--json")){
                var diagnostic=new {severity="error",message,file=(string)null,line=(int?)null,column=(int?)null,page=(int?)null};
                Console.WriteLine(new JavaScriptSerializer().Serialize(new {
                    command=args.FirstOrDefault(),ok=false,file=(string)null,result=(object)null,diagnostics=new[]{diagnostic}
                }));
            }else Console.Error.WriteLine(message);
            return 1;
        }
    }
}
