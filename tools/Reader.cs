// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows.Forms;

namespace TypstTools {
    internal static partial class NativePdf {
        internal sealed class Book:IDisposable {
            GCHandle pin;IntPtr doc;
            internal readonly int Count;
            internal Book(string file){
                byte[] bytes;
                using(var input=new BinaryReader(File.OpenRead(file)))bytes=ReadDocument(input,checked((int)input.BaseStream.Length));
                FPDF_InitLibrary();
                try{
                    pin=GCHandle.Alloc(bytes,GCHandleType.Pinned);
                    doc=FPDF_LoadMemDocument64(pin.AddrOfPinnedObject(),(UIntPtr)bytes.Length,IntPtr.Zero);
                    Require(doc!=IntPtr.Zero);Count=FPDF_GetPageCount(doc);Require(Count>0&&Count<=100000);
                }catch{Dispose();throw;}
            }
            internal Bitmap Page(int index,int width,int height){
                IntPtr page=FPDF_LoadPage(doc,index);
                Require(page!=IntPtr.Zero);
                try{
                    double ratio=FPDF_GetPageHeightF(page)/FPDF_GetPageWidthF(page);
                    Require(ratio>0.001&&ratio<1000);
                    int w=Math.Max(1,Math.Min(width,Math.Min(4096,(int)(height/ratio))));
                    int h=Math.Max(1,(int)(ratio*w));Require(h<=8192&&(long)w*h<=16777216);
                    var bmp=new Bitmap(w,h,PixelFormat.Format32bppRgb);
                    try{
                        using(var g=Graphics.FromImage(bmp))g.Clear(Color.White);
                        var data=bmp.LockBits(new Rectangle(0,0,w,h),ImageLockMode.ReadWrite,PixelFormat.Format32bppRgb);
                        try{
                            var surface=FPDFBitmap_CreateEx(w,h,3,data.Scan0,data.Stride);
                            Require(surface!=IntPtr.Zero);
                            try{FPDF_RenderPageBitmap(surface,page,0,0,w,h,0,1);}
                            finally{FPDFBitmap_Destroy(surface);}
                        }finally{bmp.UnlockBits(data);}
                        return bmp;
                    }catch{bmp.Dispose();throw;}
                }finally{FPDF_ClosePage(page);}
            }
            internal string Text(int index){
                var p=FPDF_LoadPage(doc,index);Require(p!=IntPtr.Zero);
                try{
                    var t=FPDFText_LoadPage(p);if(t==IntPtr.Zero)return "";
                    try{
                        var s=new StringBuilder();int n=Math.Min(100000,FPDFText_CountChars(t));
                        for(int i=0;i<n;i++){
                            uint v=FPDFText_GetUnicode(t,i);
                            if(v>0&&v<=0x10ffff&&(v<0xd800||v>0xdfff))s.Append(Char.ConvertFromUtf32((int)v));
                        }
                        return s.ToString();
                    }finally{FPDFText_ClosePage(t);}
                }finally{FPDF_ClosePage(p);}
            }
            public void Dispose(){
                if(doc!=IntPtr.Zero){FPDF_CloseDocument(doc);doc=IntPtr.Zero;}
                if(pin.IsAllocated)pin.Free();FPDF_DestroyLibrary();
            }
        }
    }
    internal sealed class Reader:Form {
        readonly string path;
        NativePdf.Book book;
        readonly Panel canvas=new Panel{Dock=DockStyle.Fill,AutoScroll=true,BackColor=Color.FromArgb(40,43,48)};
        readonly PictureBox page=new PictureBox{SizeMode=PictureBoxSizeMode.AutoSize};
        readonly FlowLayoutPanel bar=new FlowLayoutPanel{Dock=DockStyle.Top,AutoSize=true,Padding=new Padding(5)};
        readonly Label counter=new Label{AutoSize=true,Padding=new Padding(4,8,4,0)};
        readonly TextBox query=new TextBox{Width=145};
        readonly Timer timer=new Timer{Interval=220};
        readonly Timer changes=new Timer{Interval=900};
        bool building;
        async void Recompile(Action rebuild){
            if(building)return;
            building=true;bar.Enabled=false;counter.Text="Compiling…";
            try{
                await System.Threading.Tasks.Task.Run(rebuild);
                if(!IsDisposed)LoadBook();
            }catch(Exception e){
                if(!IsDisposed){counter.Text="Failed";Writing.Info(e.GetBaseException().Message);}
            }finally{building=false;if(!IsDisposed)bar.Enabled=true;}
        }
        int number,zoom=100;bool full;
        FormWindowState previous;
        void Button(string label,Action run){
            var b=new Button{AutoSize=true,AutoSizeMode=AutoSizeMode.GrowAndShrink,Text=label,FlatStyle=FlatStyle.Flat};
            b.FlatAppearance.BorderSize=0;b.Click+=(s,e)=>run();bar.Controls.Add(b);
        }
        internal Reader(string file,bool present,Action rebuild=null,string source=null){
            path=file;Text=Path.GetFileName(file)+" — Vez";ClientSize=new Size(940,820);StartPosition=FormStartPosition.CenterScreen;
            MinimumSize=new Size(480,340);KeyPreview=true;Font=new Font("Segoe UI",10);
            Controls.Add(canvas);Controls.Add(bar);canvas.Controls.Add(page);
            Button("‹ Previous",()=>Go(-1));bar.Controls.Add(counter);Button("Next ›",()=>Go(1));
            Button("−",()=>Zoom(-25));Button("+",()=>Zoom(25));Button("Fit",()=>{zoom=100;Draw();});
            bar.Controls.Add(query);Button("Find next",FindNext);Button("Copy page text",()=>{if(book!=null){var s=book.Text(number);if(s.Length>0)Clipboard.SetText(s);}});
            Button(rebuild==null?"Reload":"Recompile",()=>{
                if(rebuild!=null)Recompile(rebuild);else LoadBook();
            });
            if(source!=null&&rebuild!=null){
                var watch=new CheckBox{Text="On save",AutoSize=true,Margin=new Padding(5,7,4,0)};
                bar.Controls.Add(watch);
                DateTime stamp=File.GetLastWriteTimeUtc(source);
                watch.CheckedChanged+=(s,e)=>changes.Enabled=watch.Checked;
                changes.Tick+=(s,e)=>{
                    if(!File.Exists(source)||building)return;
                    var next=File.GetLastWriteTimeUtc(source);
                    if(next==stamp)return;
                    stamp=next;Recompile(rebuild);
                };
                FormClosing+=(s,e)=>{if(building)e.Cancel=true;};
            }
            Button("Full screen",Toggle);
            timer.Tick+=(s,e)=>{timer.Stop();Draw();};Resize+=(s,e)=>{timer.Stop();timer.Start();};
            Shown+=(s,e)=>{if(present)Toggle();LoadBook();};
            page.Click+=(s,e)=>{if(full)Go(1);};
            KeyDown+=(s,e)=>{
                if(e.KeyCode==Keys.F5||e.KeyCode==Keys.F11)Toggle();
                else if(e.KeyCode==Keys.Escape){if(full)Toggle();else Close();}
                else if(e.Control&&e.KeyCode==Keys.F&&!full)query.Focus();
                else if(query.Focused&&!full){if(e.KeyCode==Keys.Enter)FindNext();else return;}
                else if(e.KeyCode==Keys.Right||e.KeyCode==Keys.PageDown||e.KeyCode==Keys.Space)Go(1);
                else if(e.KeyCode==Keys.Left||e.KeyCode==Keys.PageUp)Go(-1);
                else return;e.SuppressKeyPress=true;
            };
        }
        void LoadBook(){
            if(book!=null){book.Dispose();book=null;}
            try{book=new NativePdf.Book(path);number=Math.Min(number,book.Count-1);Draw();}
            catch(Exception e){Writing.Info("Cannot read PDF. "+e.Message);Close();}
        }
        void Go(int delta){if(book!=null&&number+delta>=0&&number+delta<book.Count){number+=delta;Draw();}}
        void Zoom(int by){zoom=Math.Max(25,Math.Min(400,zoom+by));Draw();}
        void Toggle(){
            if(!full)previous=WindowState;full=!full;
            WindowState=FormWindowState.Normal;bar.Visible=!full;FormBorderStyle=full?FormBorderStyle.None:FormBorderStyle.Sizable;
            WindowState=full?FormWindowState.Maximized:previous;zoom=100;Draw();
        }
        void FindNext(){
            if(book==null||query.Text.Length==0)return;
            for(int i=1;i<=book.Count;i++){
                int j=(number+i)%book.Count;
                if(book.Text(j).IndexOf(query.Text,StringComparison.OrdinalIgnoreCase)>=0){number=j;Draw();return;}
            }
            counter.Text="Not found";
        }
        void Draw(){
            if(book==null||canvas.ClientSize.Height<40||WindowState==FormWindowState.Minimized)return;
            try{
                int width=canvas.ClientSize.Width-12,height=canvas.ClientSize.Height-12;
                var next=book.Page(number,width*zoom/100,Math.Min(8192,height*zoom/100));var old=page.Image;
                canvas.AutoScrollPosition=Point.Empty;page.Location=new Point(Math.Max(0,(width-next.Width)/2),Math.Max(0,(height-next.Height)/2));
                page.Image=next;if(old!=null)old.Dispose();
                counter.Text=(number+1)+" / "+book.Count+"   "+zoom+"%";
            }catch(Exception e){counter.Text=e.Message;}
        }
        protected override void Dispose(bool disposing){
            if(disposing){changes.Dispose();timer.Dispose();if(book!=null){book.Dispose();book=null;}if(page.Image!=null){page.Image.Dispose();page.Image=null;}}
            base.Dispose(disposing);
        }
    }
}
