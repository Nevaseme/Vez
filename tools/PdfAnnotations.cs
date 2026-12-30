// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.IO;
using System.Linq;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows.Forms;

namespace TypstTools {
    internal static partial class NativePdf {
        [DllImport(Dll)] static extern int FPDF_GetSignatureCount(IntPtr doc);
        [DllImport(Dll)] static extern int FPDF_GetSecurityHandlerRevision(IntPtr doc);
        [DllImport(Dll)] static extern uint FPDF_GetDocPermissions(IntPtr doc);
        [DllImport(Dll)] static extern int FPDFPage_GetAnnotCount(IntPtr page);
        [DllImport(Dll)] static extern IntPtr FPDFPage_GetAnnot(IntPtr page,int index);
        [DllImport(Dll)] static extern IntPtr FPDFPage_CreateAnnot(IntPtr page,int subtype);
        [DllImport(Dll)] static extern int FPDFPage_RemoveAnnot(IntPtr page,int index);
        [DllImport(Dll)] static extern void FPDFPage_CloseAnnot(IntPtr annot);
        [DllImport(Dll)] static extern int FPDFAnnot_SetStringValue(IntPtr annot,string key,byte[] value);
        [DllImport(Dll)] static extern uint FPDFAnnot_GetStringValue(IntPtr annot,string key,[Out] byte[] value,uint count);
        [DllImport(Dll)] static extern int FPDFAnnot_SetRect(IntPtr annot,float[] rect);
        [DllImport(Dll)] static extern int FPDFAnnot_SetFlags(IntPtr annot,int flags);
        [DllImport(Dll)] static extern int FPDFAnnot_AppendAttachmentPoints(IntPtr annot,float[] quad);
        [DllImport(Dll)] static extern int FPDFAnnot_SetColor(IntPtr annot,int type,uint r,uint g,uint b,uint alpha);
        [DllImport(Dll)] static extern int FPDF_SaveAsCopy(IntPtr doc,ref Writer writer,uint flags);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        delegate int WriteBlock(IntPtr self,IntPtr data,uint size);
        [StructLayout(LayoutKind.Sequential)] struct Writer { public int Version; public IntPtr Write; }
        internal sealed class Mark {
            public int page {get;set;}
            public int from {get;set;}
            public int to {get;set;}
            public string note {get;set;}
        }
        static string Attribute(IntPtr a,string key){
            uint n=FPDFAnnot_GetStringValue(a,key,null,0);
            if(n<2||n>16384)return "";
            var bytes=new byte[n];Require(FPDFAnnot_GetStringValue(a,key,bytes,n)==n);
            return Encoding.Unicode.GetString(bytes,0,(int)n-2);
        }
        static void Set(IntPtr a,string key,string value){
            Require(FPDFAnnot_SetStringValue(a,key,Encoding.Unicode.GetBytes(value+"\0"))!=0);
        }
        static void AddMark(IntPtr pg,IntPtr text,Mark mark,string id){
            var boxes=new List<float[]>();
            int pos=0;
            // The same filtered glyph indices as the PDF reader, including non-BMP characters.
            for(int i=0,n=Math.Min(100000,FPDFText_CountChars(text));i<n&&pos<mark.to;i++){
                uint c=FPDFText_GetUnicode(text,i);
                double l,r,b,t;
                if(c==0||c==13||FPDFText_GetCharBox(text,i,out l,out r,out b,out t)==0)continue;
                if(pos++<mark.from||c<32||r<=l||t<=b)continue;
                var prev=boxes.LastOrDefault();
                if(prev!=null&&l>=prev[0]&&l<=prev[2]+(t-b)*.7&&Math.Min(t,prev[1])-Math.Max(b,prev[3])>.45*(t-b)){
                    prev[1]=Math.Max(prev[1],(float)t);prev[2]=Math.Max(prev[2],(float)r);prev[3]=Math.Min(prev[3],(float)b);
                }else boxes.Add(new[]{(float)l,(float)t,(float)r,(float)b});
                Require(boxes.Count<=4096);
            }
            Require(pos==mark.to&&boxes.Count>0);
            var a=FPDFPage_CreateAnnot(pg,9); // FPDF_ANNOT_HIGHLIGHT
            Require(a!=IntPtr.Zero);
            try{
                Require(FPDFAnnot_SetRect(a,new[]{boxes.Min(x=>x[0]),boxes.Max(x=>x[1]),boxes.Max(x=>x[2]),boxes.Min(x=>x[3])})!=0);
                foreach(var q in boxes)
                    Require(FPDFAnnot_AppendAttachmentPoints(a,new[]{q[0],q[1],q[2],q[1],q[0],q[3],q[2],q[3]})!=0);
                Require(FPDFAnnot_SetColor(a,0,255,218,48,140)!=0&&FPDFAnnot_SetFlags(a,4)!=0);
                Set(a,"NM",id);Set(a,"Contents",mark.note);
            }finally{FPDFPage_CloseAnnot(a);}
        }
        static void Patch(Book book,Mark[] marks,string prefix,int[] previous,bool verify){
            var items=marks.Select((m,i)=>new{m,id=prefix+i}).ToLookup(x=>x.m.page);
            foreach(int i in previous.Concat(items.Select(g=>g.Key)).Distinct()){
                Require(i>=0&&i<book.Count);
                var page=FPDF_LoadPage(book.Document,i);Require(page!=IntPtr.Zero);
                try {
                    int count=FPDFPage_GetAnnotCount(page);Require(count>=0&&count<=100000);
                    var found=new Dictionary<string,string>();
                    for(int j=count-1;j>=0;j--){
                        IntPtr a=FPDFPage_GetAnnot(page,j);Require(a!=IntPtr.Zero);
                        string id;
                        try{
                            id=Attribute(a,"NM");
                            if(!id.StartsWith(prefix,StringComparison.Ordinal))continue;
                            found.Add(id,Attribute(a,"Contents"));
                        }finally{FPDFPage_CloseAnnot(a);}
                        if(!verify)Require(FPDFPage_RemoveAnnot(page,j)!=0);
                    }
                    if(verify){
                        Require(found.Count==items[i].Count()&&items[i].All(x=>found.ContainsKey(x.id)&&found[x.id]==x.m.note));
                    }else if(items[i].Any()){
                        var text=FPDFText_LoadPage(page);Require(text!=IntPtr.Zero);
                        try{foreach(var x in items[i])AddMark(page,text,x.m,x.id);}
                        finally{FPDFText_ClosePage(text);}
                    }
                }finally{FPDF_ClosePage(page);}
            }
        }
        static void WriteDocument(Book book,string temp){
            using(var stream=new FileStream(temp,FileMode.CreateNew,FileAccess.Write,FileShare.None)){
                var buf=new byte[65536];
                WriteBlock fn=(self,data,size)=>{
                    try{
                        if(size>Int32.MaxValue)return 0;
                        for(int offset=0;offset<(int)size;){
                            int n=Math.Min(buf.Length,(int)size-offset);
                            Marshal.Copy(IntPtr.Add(data,offset),buf,0,n);stream.Write(buf,0,n);offset+=n;
                        }
                        return 1;
                    }catch(Exception){return 0;}
                };
                var writer=new Writer{Version=1,Write=Marshal.GetFunctionPointerForDelegate(fn)};
                int ok=FPDF_SaveAsCopy(book.Document,ref writer,2);
                GC.KeepAlive(fn);Require(ok!=0);
                stream.Flush(true);
            }
        }
        internal static string Stamp(string path){
            var f=new FileInfo(path);
            return f.Length+"-"+f.LastWriteTimeUtc.ToFileTimeUtc();
        }
        static bool MayRegenerate(string path){
            // Also protect outputs routed to a custom folder under a paper.
            string name=Path.GetFileNameWithoutExtension(path)+".typ";
            var parent=Directory.GetParent(path);
            for(int i=0;i<12 && parent!=null;i++,parent=parent.Parent){
                if(File.Exists(Path.Combine(parent.FullName,name)))return true;
            }
            return false;
        }
        static bool Generated(string path){
            return path.StartsWith(Program.Prefix(Program.Cache),StringComparison.OrdinalIgnoreCase)
                ||File.Exists(Path.ChangeExtension(path,".typ"))
                ||MayRegenerate(path)
                ||path.Split(Path.DirectorySeparatorChar).Any(p=>p.Equals("target",StringComparison.OrdinalIgnoreCase));
        }
        internal static string Annotate(string source,string target,string stamp,string owner,Mark[] marks,int[] previous,bool overwrite){
            source=Program.LocalPath(source);target=Program.LocalPath(target);
            Require(Path.GetExtension(target).Equals(".pdf",StringComparison.OrdinalIgnoreCase));
            Require(marks!=null&&marks.Length<=512&&previous!=null&&previous.Length<=512
                &&marks.All(m=>m.from>=0&&m.to>m.from&&m.to<=100000&&m.note!=null&&m.note.Length<=2048&&!m.note.Contains("\0")));
            Guid check;Require(Guid.TryParseExact(owner,"N",out check));
            var prefix="Vez-"+owner+"-";
            const string changed="PDF changed on disk. Reload it before saving.";
            Program.Check(Stamp(source)==stamp,changed);
            var same=String.Equals(target,source,StringComparison.OrdinalIgnoreCase);
            Program.Check(same==overwrite,"Choose a different file name.");
            if(overwrite){
                var attr=File.GetAttributes(source);
                Program.Check(!Generated(source)&&(attr&(FileAttributes.ReadOnly|FileAttributes.ReparsePoint))==0,
                    "Use Save a copy for generated or read-only files.");
            }else Program.Check(!File.Exists(target),"Choose a new file name.");
            string temp=Path.Combine(Path.GetDirectoryName(target),".vez-"+Guid.NewGuid().ToString("N")+".tmp");
            try{
                int total;
                using(var doc=new Book(source)){
                    total=doc.Count;
                    Program.Check(FPDF_GetSignatureCount(doc.Document)==0&&FPDF_GetSecurityHandlerRevision(doc.Document)==-1&&
                        (FPDF_GetDocPermissions(doc.Document)&32)!=0,"Cannot modify a signed or protected PDF.");
                    Patch(doc,marks,prefix,previous,false);
                    WriteDocument(doc,temp);
                }
                using(var doc=new Book(temp)){
                    Require(doc.Count==total);
                    Patch(doc,marks,prefix,previous,true);
                }
                Program.Check(Stamp(source)==stamp,changed);
                if(!overwrite){File.Move(temp,target);return null;}
                string backup=source+"."+Guid.NewGuid().ToString("N")+".bak";
                File.Replace(temp,source,backup);
                return backup;
            }finally{if(File.Exists(temp))File.Delete(temp);}
        }

        internal static string SaveAnnotations(Writing w,bool direct){
            var path=Program.LocalPath(w.file);
            string dest=path;
            bool ja=w.japanese;
            if(direct){
                if(Generated(path)||w.generated){
                    Writing.Info(ja?"自動出力先の可能性があります。別名で保存してください。":"This PDF may be regenerated. Use Save a copy.");return null;
                }
                if(!Writing.Confirm((ja?"このPDFにメモを含めて保存します。共有時に相手にも見えます。元のPDFは隣に .bak として残ります。自動出力先には保存しないでください。":"Embed your notes in this PDF? Others will see them. A .bak backup will be saved beside it. Do not overwrite an automatic export.")+"\r\n"+path))return null;
            }else using(var dlg=new SaveFileDialog{FileName=Path.GetFileNameWithoutExtension(path)+"-annotated.pdf",Filter="PDF|*.pdf",RestoreDirectory=true}){
                if(dlg.ShowDialog()!=DialogResult.OK)return null;
                dest=Program.LocalPath(dlg.FileName);
            }
            string backup=Annotate(path,dest,w.fileStamp,w.owner,w.marks,w.previous,direct);
            if(backup!=null)Writing.Info((ja?"元のPDFのバックアップ":"Original PDF backup")+"\r\n"+backup);
            return Writing.Json.Serialize(new{saved=dest,direct,stamp=Stamp(dest)});
        }
    }
}
