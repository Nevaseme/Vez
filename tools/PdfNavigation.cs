// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Drawing;
using System.IO;
using System.Windows.Forms;

namespace TypstTools {
    // One thumbnail at a time even for books with thousands of pages.
    internal sealed class PdfNavigation:ToolForm {
        readonly NativePdf.Book book;
        readonly PictureBox preview=new PictureBox{Dock=DockStyle.Fill,SizeMode=PictureBoxSizeMode.Zoom,BackColor=Color.Gainsboro};
        readonly NumericUpDown number=new NumericUpDown{Minimum=1,Width=84};
        readonly Timer delay=new Timer{Interval=100};
        readonly ListBox notes=new ListBox{Dock=DockStyle.Fill,HorizontalScrollbar=true};
        readonly ListBox outline=new ListBox{Dock=DockStyle.Fill,HorizontalScrollbar=true};
        internal static string Run(Writing input){
            using(var book=new NativePdf.Book(Program.LocalPath(input.file)))
            using(var form=new PdfNavigation(book,input))return form.ShowDialog()==DialogResult.OK?form.Result:null;
        }
        int Page{get{return (int)number.Value;}}
        void Jump(){Done(Writing.Json.Serialize(new{page=Page}));}
        void Draw(){
            delay.Stop();
            var image=book.Page(Page-1,345,440);var last=preview.Image;
            preview.Image=image;if(last!=null)last.Dispose();
            Status.Text=Page+" / "+book.Count;
        }
        PdfNavigation(NativePdf.Book book,Writing input):base(Path.GetFileName(input.file)){
            this.book=book;
            bool ja=input.japanese;
            var split=new SplitContainer{Dock=DockStyle.Fill,Width=800,SplitterDistance=430};
            Body.Controls.Add(split);
            var tabs=new TabControl{Dock=DockStyle.Fill};
            split.Panel1.Controls.Add(tabs);split.Panel2.Controls.Add(preview);
            tabs.TabPages.Add(ja?"しおり":"Outline");tabs.TabPages[0].Controls.Add(outline);
            tabs.TabPages.Add(ja?"ハイライトとメモ":"Highlights and notes");tabs.TabPages[1].Controls.Add(notes);
            foreach(var entry in book.Outline())outline.Items.Add(entry);
            if(outline.Items.Count==0)outline.Items.Add(ja?"しおりはありません":"No bookmarks in this PDF");
            if(input.notes!=null)notes.Items.AddRange(input.notes);
            number.Maximum=book.Count;number.Value=Math.Min(book.Count,Math.Max(1,input.page));
            Add(TopBar,"‹",()=>{if(Page>1)number.Value--;});TopBar.Controls.Add(number);
            Add(TopBar,"›",()=>{if(Page<book.Count)number.Value++;});
            Add(TopBar,ja?"このページを確認":"Check layout",()=>{
                delay.Stop();var issue=book.Inspect(Page-1);Status.Text=issue==""?(ja?"問題は見つかりませんでした":"No issues detected"):issue;
            });
            var remove=Add(Footer,ja?"メモを削除":"Remove highlight",()=>{
                if(notes.SelectedIndex>=0&&Writing.Confirm(ja?"選択したハイライトとメモを削除しますか？":"Remove selected highlight and note?"))
                    Done(Writing.Json.Serialize(new{remove=notes.SelectedIndex}));
            });
            remove.Enabled=false;
            tabs.SelectedIndexChanged+=(s,e)=>remove.Enabled=tabs.SelectedIndex==1&&notes.SelectedIndex>=0;
            outline.SelectedIndexChanged+=(s,e)=>{
                var item=outline.SelectedItem as NativePdf.Book.Entry;
                if(item!=null&&item.Page>0)number.Value=item.Page;
            };
            notes.SelectedIndexChanged+=(s,e)=>{
                int i=notes.SelectedIndex;remove.Enabled=i>=0;
                if(i>=0&&i<input.pages.Length)number.Value=Math.Min(book.Count,Math.Max(1,input.pages[i]));
            };
            if(input.notes!=null&&input.notes.Length>0&&outline.Items[0] is string)tabs.SelectedIndex=1;
            number.ValueChanged+=(s,e)=>{delay.Stop();delay.Start();};
            delay.Tick+=(s,e)=>Safe(Draw);
            preview.Click+=(s,e)=>Jump();outline.DoubleClick+=(s,e)=>Jump();notes.DoubleClick+=(s,e)=>Jump();
            Shown+=(s,e)=>Safe(Draw);
            AcceptButton=Add(Footer,ja?"移動":"Go to page",Jump,true);
        }
        protected override void Dispose(bool disposing){
            if(disposing){delay.Dispose();if(preview.Image!=null){preview.Image.Dispose();preview.Image=null;}}
            base.Dispose(disposing);
        }
    }
}
