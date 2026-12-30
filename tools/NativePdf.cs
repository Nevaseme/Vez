// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

namespace TypstTools {
    // Shared by annotation, outline and manuscript dialogs. The editor reads
    // pages, searches and inspects layouts in the separate Rust worker.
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
        struct Box {
            public double Left,Top,Right,Bottom;
        }
    }
}
