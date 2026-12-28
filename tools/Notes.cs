// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Text.RegularExpressions;
using System.Windows.Forms;

namespace TypstTools {
    // An editable, opt-in note view. Keep Markdown punctuation in the source;
    // de-emphasize it outside the current line instead of serializing rich text.
    internal sealed class Notes:ToolForm {
        readonly RichTextBox area=new RichTextBox{Dock=DockStyle.Fill,BorderStyle=BorderStyle.None,DetectUrls=false,
            AcceptsTab=true,Font=new Font("Segoe UI",12),BackColor=Color.White,ForeColor=Color.FromArgb(33,37,45)};
        readonly Timer timer=new Timer{Interval=200};
        readonly Font title=new Font("Segoe UI",17,FontStyle.Bold),bold=new Font("Segoe UI",12,FontStyle.Bold),
            italic=new Font("Segoe UI",12,FontStyle.Italic),code=new Font("Consolas",11);
        bool formatting;int current=-1;
        static readonly Regex Token=new Regex(@"(?m)^(?:#{1,6} +[^\n]+)|\*\*[^*\n]+\*\*|\*[^*\n]+\*|\[\[[^\]\n]+\]\]|\[[^\]\n]+\]\([^\n)]*\)|\x60[^\x60\n]+\x60");
        static readonly Regex Link=new Regex(@"\[\[([^\]\n|#]+)(?:[|#][^\]\n]*)?\]\]");
        internal Notes(Writing w):base("Markdown notes"){
            Body.Controls.Add(area);area.Text=w.text;area.Select(Math.Min(w.start,area.TextLength),0);
            area.TextChanged+=(s,e)=>Schedule();area.SelectionChanged+=(s,e)=>{
                if(!formatting&&current!=area.GetLineFromCharIndex(area.SelectionStart))Schedule();
            };
            Shown+=(s,e)=>{area.Focus();area.ScrollToCaret();FormatLines();};
            timer.Tick+=(s,e)=>{timer.Stop();FormatLines();};
            Add(TopBar,"Heading",()=>Wrap("## ",""));
            Add(TopBar,"Bold",()=>Wrap("**","**"));Add(TopBar,"Italic",()=>Wrap("*","*"));
            Add(TopBar,"Code",()=>Wrap("\x60","\x60"));
            Add(TopBar,"Link note",()=>{
                string path=Writing.Pick("Link note",w.Files(@"\.(md|markdown)$").Where(f=>f!=w.file).Select(w.Relative));
                if(path!=null)area.SelectedText="[["+path+"]]";
            });
            Add(Footer,"Apply",()=>Done(w.Edit(0,w.text.Length,area.Text)),true);
            Status.Text="Current line shows the Markdown source. Apply returns changes to the editor.";
        }
        void Wrap(string left,string right){area.SelectedText=left+area.SelectedText+right;area.Focus();}
        void Schedule(){if(!formatting){timer.Stop();timer.Start();}}
        void FormatLines(){
            if(formatting||area.SelectionLength>0||area.TextLength>262144)return;
            formatting=true;
            int caret=area.SelectionStart;
            try{
                var s=area.Text;
                current=area.GetLineFromCharIndex(caret);
                area.SelectAll();area.SelectionFont=area.Font;area.SelectionColor=area.ForeColor;
                foreach(Match m in Token.Matches(s)){
                    if(m.Index<=caret&&caret<=m.Index+m.Length||area.GetLineFromCharIndex(m.Index)==current)continue;
                    area.Select(m.Index,m.Length);
                    if(m.Value.StartsWith("[")){area.SelectionColor=Color.Teal;continue;}
                    var heading=m.Value[0]=='#';
                    int n=heading?m.Value.IndexOf(' '):m.Value.StartsWith("**")?2:1;
                    area.SelectionFont=heading?title:m.Value[0]=='\x60'?code:n==2?bold:italic;
                    area.Select(m.Index,n);area.SelectionColor=Color.Silver;
                    if(!heading){area.Select(m.Index+m.Length-n,n);area.SelectionColor=Color.Silver;}
                }
            }finally{area.Select(caret,0);formatting=false;}
        }
        protected override void Dispose(bool disposing){
            if(disposing){timer.Dispose();bold.Dispose();title.Dispose();italic.Dispose();code.Dispose();}
            base.Dispose(disposing);
        }
        static bool Matches(Writing w,string from,string name,string dest,List<string> all){
            name=name.Trim();if(!name.EndsWith(".md",StringComparison.OrdinalIgnoreCase)&&!name.EndsWith(".markdown",StringComparison.OrdinalIgnoreCase))name+=".md";
            try{
                string local=w.Resolve(Path.GetDirectoryName(from),name);
                if(all.Contains(local,StringComparer.OrdinalIgnoreCase))return String.Equals(local,dest,StringComparison.OrdinalIgnoreCase);
            }catch(InvalidDataException){return false;}
            return !name.Contains("/")&&Path.GetFileName(dest).Equals(name,StringComparison.OrdinalIgnoreCase);
        }
        internal static Dictionary<string,string> Links(Writing w){
            var files=w.Files(@"\.(md|markdown)$").Take(2001).ToList();
            Program.Check(files.Count<=2000,"Choose a smaller notes folder.");
            var list=new Dictionary<string,string>();int left=16777216;
            foreach(Match match in Link.Matches(w.text)){
                string name=match.Groups[1].Value;
                var targets=files.Where(p=>Matches(w,w.file,name,p,files)).ToArray();
                if(targets.Length==0)list["Missing    "+name]=null;
                foreach(var to in targets)list["Open    "+w.Relative(to)]=to;
            }
            foreach(var file in files){
                if(file==w.file)continue;
                long bytes=new FileInfo(file).Length;
                Program.Check(bytes<=left,"Notes exceed the 16 MiB search limit.");left-=(int)bytes;
                if(Link.Matches(Writing.Read(file)).Cast<Match>().Any(m=>Matches(w,file,m.Groups[1].Value,w.file,files)))
                    list["Backlink    "+w.Relative(file)]=file;
            }
            return list;
        }
        internal static string ShowFor(Writing w,string mode){
            Program.Check(w.Extension.StartsWith(".md")||w.Extension==".markdown","Open a Markdown file first.");
            if(mode=="links"){
                var links=Links(w);
                if(links.Count==0){Writing.Info("No [[links]] or backlinks in this folder.");return null;}
                var choice=Writing.Pick("Links and backlinks",links.Keys);
                return choice==null||links[choice]==null?null:Writing.Open(links[choice]);
            }
            using(var f=new Notes(w))return f.ShowDialog()==DialogResult.OK?f.Result:null;
        }
    }
}
