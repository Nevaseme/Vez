// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.IO;
using System.Text;
using System.Drawing;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using System.Windows.Forms;

namespace TypstTools {
    internal static partial class NativePdf {
        [DllImport(Dll)] static extern IntPtr FPDF_LoadCustomDocument(IntPtr access,IntPtr password);
        [DllImport(Dll)] static extern IntPtr FPDFBookmark_GetFirstChild(IntPtr doc,IntPtr parent);
        [DllImport(Dll)] static extern IntPtr FPDFBookmark_GetNextSibling(IntPtr doc,IntPtr node);
        [DllImport(Dll)] static extern uint FPDFBookmark_GetTitle(IntPtr node,[Out] byte[] title,uint size);
        [DllImport(Dll)] static extern IntPtr FPDFBookmark_GetDest(IntPtr doc,IntPtr node);
        [DllImport(Dll)] static extern IntPtr FPDFBookmark_GetAction(IntPtr node);
        [DllImport(Dll)] static extern double FPDFText_GetFontSize(IntPtr text,int index);

        // PDFium keeps the FILEACCESS pointer until CloseDocument. Both it
        // and the managed callback must live for the entire read transaction.
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        delegate int ReadBlock(IntPtr context,uint offset,IntPtr destination,uint length);
        [StructLayout(LayoutKind.Sequential)]
        struct Access {internal uint length;internal IntPtr read,context;}
        internal sealed partial class Book {
            FileStream input;
            IntPtr access;
            ReadBlock read;
            readonly byte[] chunk=new byte[65536];
            internal IntPtr Document {get{return doc;}}
            int Read(IntPtr context,uint offset,IntPtr destination,uint length){
                try {
                    if((long)offset+length>input.Length||length>Int32.MaxValue)return 0;
                    input.Position=offset;
                    for(int pos=0;pos<length;){
                        int n=input.Read(chunk,0,Math.Min((int)length-pos,chunk.Length));
                        if(n<=0)return 0;
                        Marshal.Copy(chunk,0,IntPtr.Add(destination,pos),n);pos+=n;
                    }
                    return 1;
                }catch(Exception){return 0;}
            }
            internal Book(string path){
                FPDF_InitLibrary();
                try {
                    input=new FileStream(Program.LocalPath(path),FileMode.Open,FileAccess.Read,
                        FileShare.Read|FileShare.Delete,16384,FileOptions.RandomAccess);
                    Require(input.Length>4&&input.Length<=UInt32.MaxValue);
                    read=Read;
                    var data=new Access{length=(uint)input.Length,read=Marshal.GetFunctionPointerForDelegate(read)};
                    access=Marshal.AllocHGlobal(Marshal.SizeOf(data));
                    Marshal.StructureToPtr(data,access,false);
                    doc=FPDF_LoadCustomDocument(access,IntPtr.Zero);
                    Require(doc!=IntPtr.Zero);Count=FPDF_GetPageCount(doc);Require(Count>0&&Count<=100000);
                }catch{Dispose();throw;}
            }
            public void Dispose(){
                if(doc!=IntPtr.Zero){FPDF_CloseDocument(doc);doc=IntPtr.Zero;}
                GC.KeepAlive(read);
                if(access!=IntPtr.Zero){Marshal.FreeHGlobal(access);access=IntPtr.Zero;}
                if(input!=null)input.Dispose();
                FPDF_DestroyLibrary();
            }
            internal sealed class Entry {
                public string Title;
                public int Page;
                public override string ToString(){return Title+(Page>0?"  ·  "+Page:"");}
            }
            internal List<Entry> Outline(){
                var list=new List<Entry>();var seen=new HashSet<IntPtr>();
                Walk(IntPtr.Zero,0,list,seen);return list;
            }
            void Walk(IntPtr parent,int level,List<Entry> entries,HashSet<IntPtr> seen){
                if(level>32)return;
                for(IntPtr node=FPDFBookmark_GetFirstChild(doc,parent);
                    node!=IntPtr.Zero&&seen.Count<8192&&seen.Add(node);
                    node=FPDFBookmark_GetNextSibling(doc,node)){
                    uint size=FPDFBookmark_GetTitle(node,null,0);
                    if(size>2&&size<=2048){
                        var buf=new byte[size];
                        if(FPDFBookmark_GetTitle(node,buf,size)==size){
                            var dest=FPDFBookmark_GetDest(doc,node);
                            if(dest==IntPtr.Zero){
                                var action=FPDFBookmark_GetAction(node);
                                if(action!=IntPtr.Zero&&FPDFAction_GetType(action)==1)dest=FPDFAction_GetDest(doc,action);
                            }
                            int page=dest==IntPtr.Zero?0:1+FPDFDest_GetDestPageIndex(doc,dest);
                            entries.Add(new Entry{Title=new string(' ',2*level)+Encoding.Unicode.GetString(buf,0,(int)size-2),Page=page>Count?0:page});
                        }
                    }
                    Walk(node,level+1,entries,seen);
                }
            }
            internal int PageWords(int i){return WordCount(Text(i));}
            internal string Inspect(int index){
                IntPtr pg=FPDF_LoadPage(doc,index);Require(pg!=IntPtr.Zero);
                try{return Issues(pg);}finally{FPDF_ClosePage(pg);}
            }
        }
        internal static int WordCount(string s){
            int words=0;bool word=false;
            foreach(char c in s){
                bool next=Char.IsLetterOrDigit(c);
                if(next&&!word)words++;
                word=next;
            }
            return words;
        }

        // Compare glyph ink, not font line boxes. Exclude accents, adjacent
        // glyphs on the same baseline and tiny punctuation. Bound dense pages.
        internal static string Issues(IntPtr page){
            var labels=new List<string>();
            var text=FPDFText_LoadPage(page);
            if(text==IntPtr.Zero)return "";
            try{
                double w=FPDF_GetPageWidthF(page),h=FPDF_GetPageHeightF(page);
                bool overlap=false,clip=false;int lines=0,below=0;
                var rows=new Dictionary<int,int>();
                var cells=new Dictionary<int,List<Box>>();
                int count=Math.Min(60000,FPDFText_CountChars(text));
                for(int i=0;i<count;i++){
                    uint c=FPDFText_GetUnicode(text,i);
                    if(c<=32||c==0x3000)continue;
                    double l,r,b,t;
                    if(FPDFText_GetCharBox(text,i,out l,out r,out b,out t)==0||!(r>l&&t>b))continue;
                    if(l<-.7||r>w+.7||b<-.7||t>h+.7)clip=true;
                    if(r-l<2||t-b<3||t-b>72||b<0||t>h||w>50000||h>50000)continue;
                    int row=(int)(b/3);
                    int size;
                    if(!rows.TryGetValue(row,out size))lines++;
                    rows[row]=size+1;
                    if(t<h*.18&&t>h*.07&&FPDFText_GetFontSize(text,i)>=12)below++;
                    if(overlap||l<0||r>w||r-l>72)continue;
                    int x=(int)(l/24),y=(int)(b/24);
                    // Compare only glyphs in intersecting cells. An oversized
                    // image or long text run cannot exhaust the scan budget.
                    for(int j=Math.Max(0,y-3);j<=t/24&&!overlap;j++)
                    for(int k=Math.Max(0,x-3);k<=r/24&&!overlap;k++){
                        List<Box> candidates;
                        if(!cells.TryGetValue(j*4096+k,out candidates))continue;
                        foreach(var g in candidates){
                            if(Math.Abs(b-g.Bottom)<.45*Math.Min(g.Top-g.Bottom,t-b))continue;
                            double dx=Math.Min(r,g.Right)-Math.Max(l,g.Left);
                            double dy=Math.Min(t,g.Top)-Math.Max(b,g.Bottom);
                            if(dx>Math.Min(r-l,g.Right-g.Left)*.42 && dy>Math.Max(.8,Math.Min(t-b,g.Top-g.Bottom)*.14)){
                                overlap=true;break;
                            }
                        }
                    }
                    List<Box> group;
                    if(!cells.TryGetValue(y*4096+x,out group))cells[y*4096+x]=group=new List<Box>();
                    if(group.Count<48)group.Add(new Box{Left=l,Right=r,Bottom=b,Top=t});
                }
                // Only flag substantial objects near a physical edge. Full-bleed
                // backgrounds and isolated decorative strokes are common.
                bool image=false;int rules=0;
                int objects=Math.Min(50000,FPDFPage_CountObjects(page));
                for(int i=0;i<objects;i++){
                    var obj=FPDFPage_GetObject(page,i);
                    if(obj==IntPtr.Zero)continue;
                    int kind=FPDFPageObj_GetType(obj);
                    if(kind!=2&&kind!=3&&kind!=5)continue;
                    float l,b,r,t;
                    if(FPDFPageObj_GetBounds(obj,out l,out b,out r,out t)==0)continue;
                    if(r-l>=w*.99&&t-b>=h*.99)continue;
                    if(l>=w*.03&&r<=w*.97&&b>=h*.03&&t<=h*.97)continue;
                    if(kind==2&&r-l>w*.25&&t-b<3)rules++;
                    if(kind!=2&&r-l>w*.08&&t-b>h*.03)image=true;
                }
                if(image)labels.Add("check image near page edge");
                if(rules>=2)labels.Add("check table rules near page edge");
                if(clip)labels.Add("text outside page");
                if(overlap)labels.Add("possible text overlap");
                if(below>=3&&lines>2){
                    int last=rows.Keys.Where(k=>k*3>h*.07).DefaultIfEmpty(0).Min();
                    if(last>0&&last*3<h*.18&&rows[last]<52&&rows[last]>=3)labels.Add("check heading at page end");
                }
            }finally{FPDFText_ClosePage(text);}
            return String.Join(", ",labels);
        }
    }
}
