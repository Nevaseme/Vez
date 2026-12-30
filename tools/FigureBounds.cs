// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;

namespace TypstTools {
    internal static partial class NativePdf {
        // The editor wraps only eligible expressions in temporary Typst links.
        // Use the compiler's own geometry (including nested transforms) instead
        // of guessing page positions from source lines or the text of cells.
        internal static string FigureBounds(Writing w){
            Program.Check(w.text!=null && Regex.IsMatch(w.layoutToken??"","^[0-9a-f]{1,40}$"),"Invalid layout request");
            var id=Guid.NewGuid().ToString("N");
            string input=Path.Combine(w.Dir,".vez-layout-"+id+".typ");
            string output=Path.Combine(Path.GetTempPath(),"vez-layout-"+id+".pdf");
            Program.CheckPath(w.root,input);
            try{
                // Keep relative imports anchored to the original folder. A
                // closed or interrupted request must not leave a source copy.
                using(var file=new FileStream(input,FileMode.CreateNew,FileAccess.Write,FileShare.Read|FileShare.Delete,
                    4096,FileOptions.DeleteOnClose)){
                    var source=Program.Utf8.GetBytes(w.text);
                    file.Write(source,0,source.Length);
                    file.Flush();
                    Documents.Compile(Manuscript.Runtime,"compile"+Compilation.Arguments(w.root)+
                        " --root "+Program.QuoteArg(w.root)+" "+Program.QuoteArg(input)+" "+Program.QuoteArg(output),w.root);
                }
                Program.Check(new FileInfo(output).Length<=128*1024*1024,"The layout PDF exceeds 128 MiB.");
                return Measure(File.ReadAllBytes(output),"https://vez.invalid/"+w.layoutToken+"/");
            }finally{if(File.Exists(output))File.Delete(output);}
        }

        static string Measure(byte[] pdf,string prefix){
            var handle=GCHandle.Alloc(pdf,GCHandleType.Pinned);
            try{
                FPDF_InitLibrary();
                var doc=FPDF_LoadMemDocument64(handle.AddrOfPinnedObject(),(UIntPtr)pdf.Length,IntPtr.Zero);
                Require(doc!=IntPtr.Zero);
                try {
                    int total=FPDF_GetPageCount(doc);
                    Require(total>0 && total<=4096);
                    var boxes=new Dictionary<int,float[]>();
                    var split=new HashSet<int>();
                    for(int i=0;i<total;i++){
                        var page=FPDF_LoadPage(doc,i);
                        Require(page!=IntPtr.Zero);
                        try {
                            float w=FPDF_GetPageWidthF(page),h=FPDF_GetPageHeightF(page);
                            foreach(object[] link in Links(doc,page,h)){
                                string target=(string)link[4];
                                int n;
                                if(!target.StartsWith(prefix,StringComparison.Ordinal)||!Int32.TryParse(target.Substring(prefix.Length),out n)||n<0)continue;
                                float[] box;
                                if(!boxes.TryGetValue(n,out box)){
                                    boxes[n]=new float[]{n,i,(float)link[0],(float)link[1],(float)link[2],(float)link[3],w,h};
                                }else if(box[1]!=i)split.Add(n);
                                else {
                                    box[2]=Math.Min(box[2],(float)link[0]);box[3]=Math.Min(box[3],(float)link[1]);
                                    box[4]=Math.Max(box[4],(float)link[2]);box[5]=Math.Max(box[5],(float)link[3]);
                                }
                            }
                        } finally {FPDF_ClosePage(page);}
                    }
                    foreach(int key in split)boxes.Remove(key);
                    return Writing.Json.Serialize(boxes.Values);
                }finally{FPDF_CloseDocument(doc);}
            }finally{handle.Free();FPDF_DestroyLibrary();}
        }
    }
}
