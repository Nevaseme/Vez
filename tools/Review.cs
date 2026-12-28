// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Text;
using System.Windows.Forms;
using W=System.Windows;
using WC=System.Windows.Controls;

namespace TypstTools {
    internal sealed class Remark {
        public string quote,comment,replacement,author;
        public int at;
        public string document,context;
        internal static string ContextAt(string text,int at,int size){
            int start=Math.Max(0,at-24),end=Math.Min(text.Length,at+size+24);
            if(start>0&&Char.IsLowSurrogate(text[start]))start--;
            if(end<text.Length&&Char.IsLowSurrogate(text[end]))end++;
            return Program.Hash(text.Substring(start,end-start));
        }
        public override string ToString(){
            return (replacement==null?"Comment":"Suggestion")+"   "+author+"   "+comment.Replace("\n"," ");
        }
        internal int Locate(string text){
            if(String.IsNullOrEmpty(quote))return -1;
            if(at>=0&&at<=text.Length-quote.Length&&String.CompareOrdinal(text,at,quote,0,quote.Length)==0
                &&document!=null&&Program.Hash(text)==document)return at;
            int i=text.IndexOf(quote,StringComparison.Ordinal);
            if(i<0||text.IndexOf(quote,i+1,StringComparison.Ordinal)>=0)return -1;
            if(context!=null&&ContextAt(text,i,quote.Length)!=context)return -1;
            return i;
        }
    }
    internal sealed class Review:ToolForm {
        readonly Writing w;
        readonly string file;
        string original;
        readonly ListBox rows=new ListBox{Dock=DockStyle.Top,Height=125,HorizontalScrollbar=true};
        readonly TextBox remark=Box(false),before=Box(true),after=Box(false);
        readonly TextBox author=new TextBox{Width=116};
        readonly CheckBox change=new CheckBox{Text="Suggest replacement",AutoSize=true};
        static TextBox Box(bool read){
            return new TextBox{Multiline=true,Dock=DockStyle.Fill,ReadOnly=read,ScrollBars=ScrollBars.Vertical,MaxLength=65535};
        }
        internal Review(Writing w):base("Review"){
            this.w=w;file=w.file+".vez-review.json";
            Program.CheckPath(w.root,file);
            original=File.Exists(file)?Writing.Read(file,2097152):null;
            if(original!=null)foreach(var x in Writing.Json.Deserialize<Remark[]>(original))rows.Items.Add(x);
            var layout=new TableLayoutPanel{ColumnCount=2,RowCount=3,Dock=DockStyle.Fill};
            layout.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute,135));layout.ColumnStyles.Add(new ColumnStyle(SizeType.Percent,100));
            foreach(var label in new[]{"Selected text","Comment","Replacement"}){
                int i=layout.RowStyles.Count;layout.RowStyles.Add(new RowStyle(SizeType.Percent,33));
                layout.Controls.Add(Caption(label),0,i);
            }
            layout.Controls.Add(before,1,0);layout.Controls.Add(remark,1,1);layout.Controls.Add(after,1,2);
            Body.Controls.Add(layout);Body.Controls.Add(rows);
            TopBar.Controls.Add(Caption("Name"));TopBar.Controls.Add(author);TopBar.Controls.Add(change);
            Add(TopBar,"New",()=>{rows.ClearSelected();Display();});
            Add(TopBar,"Save comment",SaveComment);
            Add(Footer,"Apply to editor",Apply,true);
            Add(Footer,"Reject / Resolve",()=>{
                if(rows.SelectedIndex>=0&&Writing.Confirm("Remove this comment or suggestion?")){
                    var items=rows.Items.Cast<Remark>().ToList();items.RemoveAt(rows.SelectedIndex);Store(items);Display();
                }
            });
            change.CheckedChanged+=(s,e)=>after.Enabled=change.Checked;
            rows.SelectedIndexChanged+=(s,e)=>Display();Display();
        }
        void Display(){
            var x=rows.SelectedItem as Remark;
            before.Text=x==null?w.Selected:x.quote;remark.Text=x==null?"":x.comment;author.Text=x==null?"":x.author;
            change.Checked=x!=null&&x.replacement!=null;after.Enabled=change.Checked;
            after.Text=change.Checked?x.replacement:before.Text;
            Status.Text=x==null?"Select text in the editor before adding a comment. Comments are saved beside the document.":
                (x.Locate(w.text)<0?"Text changed or ambiguous. Check the original.":"Review the replacement, then apply. Resolve after saving.");
        }
        void Store(List<Remark> items){
            Program.CheckPath(w.root,file);
            Program.Check(original==(File.Exists(file)?Writing.Read(file,2097152):null),"Review changed. Reopen Review.");
            string next=Writing.Json.Serialize(items);Program.Check(Program.Utf8.GetByteCount(next)<=2097152,"Review is too large.");
            Writing.Replace(file,next);original=next;
            rows.Items.Clear();rows.Items.AddRange(items.ToArray());
        }
        void SaveComment(){
            var old=rows.SelectedItem as Remark;
            var next=new Remark{at=old==null?w.start:old.at,quote=old==null?w.Selected:old.quote,
                comment=remark.Text.Trim(),replacement=change.Checked?after.Text.Replace("\r\n","\n"):null,author=author.Text.Trim()};
            Program.Check(next.quote.Length>0&&next.quote.Length<=65535,"Select a passage of up to 65,535 characters.");
            next.document=old==null?Program.Hash(w.text):old.document;
            next.context=old==null?Remark.ContextAt(w.text,w.start,w.Selected.Length):old.context;
            Program.Check(next.comment.Length>0||next.replacement!=null,"Write a comment or suggestion.");
            var items=rows.Items.Cast<Remark>().ToList();
            if(old==null)items.Add(next);else items[rows.SelectedIndex]=next;
            Store(items);rows.SelectedItem=next;
        }
        void Apply(){
            var x=rows.SelectedItem as Remark;
            Program.Check(x!=null&&x.replacement!=null,"Select a saved suggestion.");
            int at=x.Locate(w.text);Program.Check(at>=0,"The original text changed or matches more than once.");
            Done(w.Edit(at,at+x.quote.Length,after.Text));
        }
        internal static string Start(Writing w,string mode){
            if(mode=="recovery")return History.Show(w);
            if(mode=="spell")return Spelling(w);
            using(var f=new Review(w))return f.ShowDialog()==DialogResult.OK?f.Result:null;
        }
        static string Spelling(Writing w){
            var lang=Writing.Pick("Spelling language",new[]{"en-US","en-GB","fr-FR","de-DE","es-ES","it-IT"});
            if(lang==null)return null;
            int a=w.start==w.end?0:w.start,b=w.start==w.end?w.text.Length:w.end;
            var editor=new WC.TextBox{Text=w.text.Substring(a,b-a),AcceptsReturn=true,AcceptsTab=true,FontSize=16,
                TextWrapping=W.TextWrapping.Wrap,VerticalScrollBarVisibility=WC.ScrollBarVisibility.Auto,
                Padding=new W.Thickness(18),Language=W.Markup.XmlLanguage.GetLanguage(lang)};
            WC.SpellCheck.SetIsEnabled(editor,true);
            var apply=new WC.Button{Content="Apply",Margin=new W.Thickness(10),Padding=new W.Thickness(14,6,14,6),HorizontalAlignment=W.HorizontalAlignment.Right};
            var panel=new WC.DockPanel();WC.DockPanel.SetDock(apply,WC.Dock.Bottom);panel.Children.Add(apply);panel.Children.Add(editor);
            var win=new W.Window{Content=panel,Title="Spelling · "+lang+" — Vez",Width=850,Height=600,WindowStartupLocation=W.WindowStartupLocation.CenterScreen};
            apply.Click+=(s,e)=>win.DialogResult=true;
            return win.ShowDialog()==true?w.Edit(a,b,editor.Text):null;
        }
    }

    internal static class History {
        internal static string DirectoryFor(string file){
            return Path.Combine(Path.GetDirectoryName(Program.Cache),"writing-drafts",Program.Hash(file.ToUpperInvariant()));
        }
        internal static void Save(string file,string text){
            var folder=Directory.CreateDirectory(DirectoryFor(file));
            var all=folder.GetFiles("*.txt").OrderByDescending(x=>x.Name).ToList();
            if(all.Count>0&&Writing.Read(all[0].FullName)==text)return;
            Writing.Create(Path.Combine(folder.FullName,DateTime.UtcNow.ToString("yyyyMMddHHmmssfffffff")+".txt"),text);
            long bytes=Program.Utf8.GetByteCount(text);
            for(int i=0;i<all.Count;i++){
                bytes+=all[i].Length;
                if(i>=7||bytes>16777216)all[i].Delete();
            }
        }
        internal static string Diff(string old,string next){
            var left=old.Split('\n');var right=next.Split('\n');int a=0,b=0;
            while(a<left.Length&&a<right.Length&&left[a]==right[a])a++;
            while(b<left.Length-a&&b<right.Length-a&&left[left.Length-1-b]==right[right.Length-1-b])b++;
            if(a==left.Length&&a==right.Length)return "No changes.";
            var s=new StringBuilder("From line "+(a+1)+"\n");
            foreach(var line in left.Skip(a).Take(left.Length-a-b))s.Append("- ").AppendLine(line);
            foreach(var line in right.Skip(a).Take(right.Length-a-b))s.Append("+ ").AppendLine(line);
            return s.ToString();
        }
        internal static string Show(Writing w){
            var folder=Directory.CreateDirectory(DirectoryFor(w.file));
            var candidates=folder.GetFiles("*.txt").OrderByDescending(x=>x.Name).ToArray();
            var list=new List<string>{"Save a local snapshot","Compare with saved file","Auto-snapshot this session (every 60 s)","Stop auto-snapshots"};
            list.AddRange(candidates.Select((x,i)=>"Restore "+x.LastWriteTime.ToString("yyyy-MM-dd  HH:mm:ss")+"   #"+(i+1)));
            var pick=Writing.Pick("Local drafts",list);
            if(pick==null)return null;
            int index=list.IndexOf(pick);
            if(index==0){Save(w.file,w.text);return null;}
            if(index==2||index==3){
                if(index==2)Save(w.file,w.text);
                return Writing.Json.Serialize(new{autosave=index==2});
            }
            string next=Writing.Read(index==1?w.file:candidates[index-4].FullName);
            if(next==w.text){Writing.Info("No differences.");return null;}
            using(var dlg=new Compare(Diff(w.text,next))){
                if(dlg.ShowDialog()!=DialogResult.OK)return null;
            }
            Save(w.file,w.text);return w.Edit(0,w.text.Length,next);
        }
        sealed class Compare:ToolForm {
            public Compare(string diff):base("Review draft"){
                var box=new RichTextBox{Dock=DockStyle.Fill,ReadOnly=true,BackColor=Color.White,DetectUrls=false,WordWrap=false,Font=new Font("Consolas",11)};
                Body.Controls.Add(box);
                box.Text=diff;
                if(diff.Length<200000){
                    foreach(System.Text.RegularExpressions.Match line in System.Text.RegularExpressions.Regex.Matches(box.Text,@"(?m)^[+-] .*")){
                        box.Select(line.Index,line.Length);box.SelectionColor=line.Value.StartsWith("-")?Color.Firebrick:Color.DarkGreen;
                    }
                }
                box.Select(0,0);box.ScrollToCaret();Add(Footer,"Restore to editor",()=>Done("restore"),true);
                Status.Text="The file on disk will not change until you save.";
            }
        }
    }
}
