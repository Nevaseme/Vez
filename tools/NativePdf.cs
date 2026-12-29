// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Web.Script.Serialization;

namespace TypstTools {
    // PDFium runs in this short-lived helper. No scripting, external file
    // callbacks, forms, shell launches or PDF actions are enabled.
    internal static partial class NativePdf {
        const string Dll="pdfium.dll";
        [DllImport(Dll)] static extern void FPDF_InitLibrary();
        [DllImport(Dll)] static extern void FPDF_DestroyLibrary();
        [DllImport(Dll)] static extern IntPtr FPDF_LoadMemDocument64(IntPtr data,UIntPtr size,IntPtr password);
        [DllImport(Dll)] static extern void FPDF_CloseDocument(IntPtr doc);
        [DllImport(Dll)] static extern int FPDF_GetPageCount(IntPtr doc);
        [DllImport(Dll)] static extern IntPtr FPDF_LoadPage(IntPtr doc,int index);
        [DllImport(Dll)] static extern void FPDF_ClosePage(IntPtr pg);
        [DllImport(Dll)] static extern int FPDFPage_CountObjects(IntPtr pg);
        [DllImport(Dll)] static extern IntPtr FPDFPage_GetObject(IntPtr pg,int index);
        [DllImport(Dll)] static extern int FPDFPageObj_GetType(IntPtr obj);
        [DllImport(Dll)] static extern int FPDFPageObj_GetBounds(IntPtr obj,out float l,out float b,out float r,out float t);
        [DllImport(Dll)] static extern float FPDF_GetPageWidthF(IntPtr pg);
        [DllImport(Dll)] static extern float FPDF_GetPageHeightF(IntPtr pg);
        [DllImport(Dll)] static extern IntPtr FPDFBitmap_CreateEx(int w,int h,int format,IntPtr data,int stride);
        [DllImport(Dll)] static extern void FPDFBitmap_Destroy(IntPtr bitmap);
        [DllImport(Dll)] static extern void FPDF_RenderPageBitmap(IntPtr bitmap,IntPtr pg,int x,int y,int w,int h,int rotate,int flags);
        [DllImport(Dll)] static extern IntPtr FPDFText_LoadPage(IntPtr page);
        [DllImport(Dll)] static extern void FPDFText_ClosePage(IntPtr text);
        [DllImport(Dll)] static extern int FPDFText_CountChars(IntPtr text);
        [DllImport(Dll)] static extern uint FPDFText_GetUnicode(IntPtr text,int i);
        [DllImport(Dll)] static extern int FPDFText_GetCharBox(IntPtr text,int i,out double l,out double r,out double b,out double t);
        [DllImport(Dll)] static extern int FPDFLink_Enumerate(IntPtr page,ref int position,out IntPtr link);
        [StructLayout(LayoutKind.Sequential)] struct Rect {public float left,top,right,bottom;}
        [DllImport(Dll)] static extern int FPDFLink_GetAnnotRect(IntPtr link,out Rect rect);
        [DllImport(Dll)] static extern IntPtr FPDFLink_GetAction(IntPtr link);
        [DllImport(Dll)] static extern IntPtr FPDFLink_GetDest(IntPtr doc,IntPtr link);
        [DllImport(Dll)] static extern IntPtr FPDFAction_GetDest(IntPtr doc,IntPtr action);
        [DllImport(Dll)] static extern uint FPDFAction_GetType(IntPtr action);
        [DllImport(Dll)] static extern uint FPDFAction_GetURIPath(IntPtr doc,IntPtr action,byte[] data,uint len);
        [DllImport(Dll)] static extern int FPDFDest_GetDestPageIndex(IntPtr doc,IntPtr dest);
        static void Require(bool ok){Program.Check(ok,"Cannot read this PDF page.");}
        static List<object> Links(IntPtr doc,IntPtr pg,float h){
            var list=new List<object>();
            int pos=0;
            IntPtr link;
            while(list.Count<4096&&FPDFLink_Enumerate(pg,ref pos,out link)!=0){
                Rect rect;
                if(FPDFLink_GetAnnotRect(link,out rect)==0)continue;
                var action=FPDFLink_GetAction(link);
                var dest=FPDFLink_GetDest(doc,link);
                string target=null;
                if(action!=IntPtr.Zero){
                    uint kind=FPDFAction_GetType(action);
                    if(kind==1)dest=FPDFAction_GetDest(doc,action);
                    if(kind==3){
                        var bytes=new byte[4096];
                        uint len=FPDFAction_GetURIPath(doc,action,bytes,(uint)bytes.Length);
                        if(len>1&&len<=bytes.Length)target=Encoding.UTF8.GetString(bytes,0,(int)len-1);
                    }
                }
                if(dest!=IntPtr.Zero)target="#"+FPDFDest_GetDestPageIndex(doc,dest);
                if(target!=null)list.Add(new object[]{rect.left,h-rect.top,rect.right,h-rect.bottom,target});
            }
            return list;
        }
        static List<float[]> Images(IntPtr pg,float height){
            const int ImageObject=3;
            var images=new List<float[]>();
            int count=Math.Min(100000,FPDFPage_CountObjects(pg));
            for(int i=0;i<count && images.Count<512;i++){
                var obj=FPDFPage_GetObject(pg,i);
                if(obj==IntPtr.Zero || FPDFPageObj_GetType(obj)!=ImageObject)continue;
                float left,bottom,right,top;
                if(FPDFPageObj_GetBounds(obj,out left,out bottom,out right,out top)!=0)
                    images.Add(new[]{left,height-top,right,height-bottom});
            }
            return images;
        }
        // A worker has one path. Cache only the most recent small text/link
        // map while scrolling. Do not keep file handles or page images here.
        sealed class BandCache {
            long length,ticks;
            int page,mode;
            internal byte[] Header;
            internal void Select(string path,int index,int kind){
                var f=new FileInfo(path);
                if(page!=index||mode!=kind||length!=f.Length||ticks!=f.LastWriteTimeUtc.Ticks)Header=null;
                page=index;mode=kind;length=f.Length;ticks=f.LastWriteTimeUtc.Ticks;
            }
        }
        static byte[] PageHeader(IntPtr doc,IntPtr pg,int total,float w,float h,bool dark,bool band){
            var chars=new List<double[]>();
            var text=FPDFText_LoadPage(pg);
            if(text!=IntPtr.Zero)try{
                int count=Math.Min(100000,FPDFText_CountChars(text));
                for(int i=0;i<count;i++){
                    uint c=FPDFText_GetUnicode(text,i);
                    double left,right,bottom,glyphTop;
                    if(c==0||c==13||FPDFText_GetCharBox(text,i,out left,out right,out bottom,out glyphTop)==0)continue;
                    chars.Add(new double[]{c,Math.Round(left,2),Math.Round(h-glyphTop,2),Math.Round(right,2),Math.Round(h-bottom,2)});
                }
            }finally{FPDFText_ClosePage(text);}
            var links=Links(doc,pg,h);
            var meta=dark||band?new object[]{total,w,h,chars,links,dark?Images(pg,h):new List<float[]>()}
                                 :new object[]{total,w,h,chars,links};
            return Program.Utf8.GetBytes(new JavaScriptSerializer{MaxJsonLength=16*1024*1024}.Serialize(meta));
        }
        static void Frame(IntPtr doc,int index,int width,BinaryWriter output,bool framed,bool dark,int top,int end,BandCache cache=null){
            int total=FPDF_GetPageCount(doc);
            Require(total>0&&total<=100000&&index>=0&&index<total);
            IntPtr pg=FPDF_LoadPage(doc,index);
            Require(pg!=IntPtr.Zero);
            try{
                float w=FPDF_GetPageWidthF(pg),h=FPDF_GetPageHeightF(pg);
                Require(w>0&&h>0&&w<1e6&&h<1e6);
                int height=checked((int)Math.Ceiling(width*(double)h/w));
                bool band=end!=0;
                Require(width==0||(width>0&&width<=3072&&height>0&&height<=16384));
                if(band){
                    Require(width>0&&top>=0&&top<end&&end<=16384);
                    // A page can have a different aspect ratio from the previous
                    // page. Return actual bounds so the reader can reflow it.
                    if(top>=height)top=(height-1)/256*256;
                    end=Math.Min(height,end);
                }else end=height;
                int rows=end-top;
                Require((long)width*rows<=16777216);
                byte[] header=cache==null?null:cache.Header;
                if(header==null){
                    header=PageHeader(doc,pg,total,w,h,dark,band);
                    if(cache!=null&&header.Length<=512*1024)cache.Header=header;
                }
                // Only the two pixel offsets depend on the requested strip.
                int prefix=header.Length-(band?1:0);
                byte[] tail=band?System.Text.Encoding.ASCII.GetBytes(String.Format(System.Globalization.CultureInfo.InvariantCulture,",{0},{1}]",height,top)):null;
                int length=prefix+(band?tail.Length:0);
                if(framed)output.Write(checked(4+length+width*rows*4));
                output.Write(length);
                output.Write(header,0,prefix);
                if(band)output.Write(tail);
                if(width==0)return;
                var data=new byte[width*rows*4];
                for(int i=0;i<data.Length;i++)data[i]=255;
                var handle=GCHandle.Alloc(data,GCHandleType.Pinned);
                try{
                    var bmp=FPDFBitmap_CreateEx(width,rows,4,handle.AddrOfPinnedObject(),width*4);
                    Require(bmp!=IntPtr.Zero);
                    try{FPDF_RenderPageBitmap(bmp,pg,0,-top,width,height,0,1);}
                    finally{FPDFBitmap_Destroy(bmp);}
                    output.Write(data);
                }finally{handle.Free();}
            }finally{FPDF_ClosePage(pg);}
        }
        // A text-only check treats every plot as a blank page. Render one
        // small thumbnail at a time, ignoring running headers and page numbers.
        static void BlankPages(IntPtr doc,BinaryWriter output){
            int total=FPDF_GetPageCount(doc);
            Require(total>0 && total<=4096);
            var empty=new List<object>();
            const int w=144,h=192;
            var data=new byte[w*h*4];
            var handle=GCHandle.Alloc(data,GCHandleType.Pinned);
            try {
                var bmp=FPDFBitmap_CreateEx(w,h,4,handle.AddrOfPinnedObject(),w*4);
                Require(bmp!=IntPtr.Zero);
                try{
                    for(int i=0;i<total;i++){
                        var page=FPDF_LoadPage(doc,i);
                        Require(page!=IntPtr.Zero);
                        try {
                            for(int j=0;j<data.Length;j++)data[j]=255;
                            FPDF_RenderPageBitmap(bmp,page,0,0,w,h,0,0);
                            bool ink=false;
                            for(int j=16*w*4;j<(h-16)*w*4;j+=4){
                                if(data[j]<247||data[j+1]<247||data[j+2]<247){ink=true;break;}
                            }
                            var problem=ink ? Issues(page) : "possibly blank";
                            if(problem.Length>0)empty.Add(new object[]{i+1,problem});
                        } finally {FPDF_ClosePage(page);}
                    }
                } finally {FPDFBitmap_Destroy(bmp);}
            } finally {handle.Free();}
            var json=Program.Utf8.GetBytes(new JavaScriptSerializer().Serialize(empty));
            output.Write(json.Length);output.Write(json);
        }
        struct Box {
            public double Left,Top,Right,Bottom;
        }
        static void Search(IntPtr doc,BinaryReader input,BinaryWriter output,bool framed){
            int length=input.ReadInt32();
            Require(length>0&&length<=16384);
            byte[] bytes=input.ReadBytes(length);
            Require(bytes.Length==length);
            string query=Program.Utf8.GetString(bytes);
            Require(query.Length>0);
            var hits=new List<object>();
            int total=FPDF_GetPageCount(doc);
            // Reuse page storage for this query only. PDFium indexes glyphs,
            // whereas String.IndexOf and the query length use UTF-16 units.
            var line=new StringBuilder();
            var coords=new List<Box>();
            var indexes=new List<int>();
            for(int page=0;page<total&&hits.Count<5000;page++){
                var pg=FPDF_LoadPage(doc,page);
                if(pg==IntPtr.Zero)continue;
                try{
                    var text=FPDFText_LoadPage(pg);
                    if(text==IntPtr.Zero)continue;
                    try{
                        line.Clear();
                        coords.Clear();
                        indexes.Clear();
                        int count=Math.Min(100000,FPDFText_CountChars(text));
                        float height=FPDF_GetPageHeightF(pg);
                        for(int i=0;i<count;i++){
                            uint c=FPDFText_GetUnicode(text,i);
                            double l,r,b,t;
                            if(c==0||c==13||FPDFText_GetCharBox(text,i,out l,out r,out b,out t)==0)continue;
                            if(c>65535&&c<=0x10ffff){
                                // A BMP-only page has a one-to-one mapping.
                                if(indexes.Count==0)
                                    for(int j=0;j<coords.Count;j++)indexes.Add(j);
                                indexes.Add(coords.Count);
                                line.Append(Char.ConvertFromUtf32((int)c));
                            }else line.Append((char)c);
                            if(indexes.Count!=0)indexes.Add(coords.Count);
                            coords.Add(new Box{Left=l,Top=height-t,Right=r,Bottom=height-b});
                        }
                        if(line.Length<query.Length)continue;
                        string value=line.ToString();
                        for(int begin=0;hits.Count<5000;){
                            int match=value.IndexOf(query,begin,StringComparison.OrdinalIgnoreCase);
                            if(match<0)break;
                            int start=indexes.Count==0?match:indexes[match];
                            begin=match+query.Length;
                            int end=indexes.Count==0?begin:indexes[begin-1]+1;
                            // Live only needs the hit bounds after a search, not a copy of the PDF.
                            Box box=coords[start];
                            for(int j=start+1;j<end;j++){
                                var next=coords[j];
                                box.Left=Math.Min(box.Left,next.Left); box.Top=Math.Min(box.Top,next.Top);
                                box.Right=Math.Max(box.Right,next.Right); box.Bottom=Math.Max(box.Bottom,next.Bottom);
                            }
                            hits.Add(new object[]{page,start,end,coords[start].Left,coords[start].Top,
                                new[]{box.Left,box.Top,box.Right,box.Bottom}});
                        }
                    }finally{FPDFText_ClosePage(text);}
                }finally{FPDF_ClosePage(pg);}
            }
            var result=Program.Utf8.GetBytes(new JavaScriptSerializer().Serialize(hits));
            if(framed)output.Write(result.Length);
            output.Write(result);
        }

        static byte[] ReadDocument(BinaryReader input,int length){
            Require(length>4&&length<=256*1024*1024);
            var data=input.ReadBytes(length);
            Require(data.Length==length);
            return data;
        }
        static void ProcessRequest(string path,int index,int width,int kind,
                                   BinaryReader input,BinaryWriter output,bool framed){
            if(path!="-"){
                using(var book=new Book(path)){
                    Dispatch(book.Document,index,width,kind,input,output,framed);
                }
                return;
            }
            var bytes=ReadDocument(input,input.ReadInt32());
            var handle=GCHandle.Alloc(bytes,GCHandleType.Pinned);
            try{
                FPDF_InitLibrary();
                var doc=FPDF_LoadMemDocument64(handle.AddrOfPinnedObject(),(UIntPtr)bytes.Length,IntPtr.Zero);
                Require(doc!=IntPtr.Zero);
                try{
                    Dispatch(doc,index,width,kind,input,output,framed);
                }finally{FPDF_CloseDocument(doc);}
            }finally{handle.Free();FPDF_DestroyLibrary();}
        }
        static void Dispatch(IntPtr doc,int index,int width,int kind,BinaryReader input,BinaryWriter output,bool framed){
            if(kind==2)BlankPages(doc,output);
            else if(kind==1)Search(doc,input,output,framed);
            else Frame(doc,index,width,output,framed,kind==3,0,0);
        }
        internal static void Run(string path,int index,int width,bool search){
            Require(File.Exists(Path.Combine(AppDomain.CurrentDomain.BaseDirectory,Dll)));
            using(var input=new BinaryReader(Console.OpenStandardInput()))
            using(var output=new BinaryWriter(Console.OpenStandardOutput()))
                ProcessRequest(path,index,width,search?1:0,input,output,false);
        }
        internal static void Serve(string path){
            Require(File.Exists(Path.Combine(AppDomain.CurrentDomain.BaseDirectory,Dll)));
            using(var input=new BinaryReader(Console.OpenStandardInput()))
            using(var output=new BinaryWriter(Console.OpenStandardOutput())){
                // One fixed source per worker. Only a clean EOF between
                // requests is valid. A truncated payload terminates the stream.
                var cache=new BandCache();
                int kind;
                while((kind=input.BaseStream.ReadByte())!=-1){
                    Require(kind<=3||(path!="-"&&(kind==4||kind==5)));
                    int index=input.ReadInt32(),width=input.ReadInt32();
                    if(kind==4||kind==5){
                        int top=input.ReadInt32(),end=input.ReadInt32();
                        Require(end>0);
                        cache.Select(path,index,kind);
                        using(var book=new Book(path))
                            Frame(book.Document,index,width,output,true,kind==5,top,end,cache);
                    }else ProcessRequest(path,index,width,kind,input,output,true);
                    output.Flush();
                }
            }
        }
    }
}
