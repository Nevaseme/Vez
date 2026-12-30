// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.RegularExpressions;
using System.Windows.Forms;

namespace TypstTools {
    internal sealed class GridEdit {
        public List<string[]> rows;
        public string caption="",label="",fill="",rule="0.5",align="auto";
        public bool header=true;
        public List<int[]> merges=new List<int[]>();
        internal const string Start="// vez-table ",End="// end-vez-table";
        internal static string Figure(string code,string name,string id){
            Program.Check(id.Length==0||Regex.IsMatch(id,@"^[\w:-]+$"),"Use a label without spaces or brackets.");
            if(name.Length==0&&id.Length==0)return code;
            return "#figure(\n  "+code.TrimStart('#')+(name.Length==0?"":",\n  caption: [#text("+Program.Literal(name)+")]")+"\n)"+(id.Length==0?"":" <"+id+">");
        }
        internal string Source(bool plainCells=false){
            Program.Check(rows!=null&&rows.Count>0&&rows.Count<=Tables.MaxRows&&rows[0]!=null,"Invalid table.");
            int cols=rows[0].Length;
            Program.Check(cols>0&&cols<=Tables.MaxCols&&rows.Count*cols<=Tables.MaxCells&&rows.All(r=>r!=null&&r.Length==cols),"Invalid table size.");
            Program.Check(Regex.IsMatch(rule,@"^(0|0\.5|1|1\.5|2)$")&&Regex.IsMatch(fill,@"^(|[A-Fa-f0-9]{6})$")&&
                new[]{"auto","left","center","right"}.Contains(align),"Invalid table style.");
            // An unstyled sheet stays readable and editable without a sidecar
            // or serialized copy, even after changing values in the grid.
            if(plainCells && !header && rule=="0.5" && align=="auto" && fill=="" && caption=="" && label=="" && merges.Count==0){
                var plain=new StringBuilder("#table(\n  columns: "+cols+",\n");
                foreach(var row in rows)
                    plain.Append("  "+String.Join(", ",row.Select(v=>"[#text("+Program.Literal(v??"")+")]"))+",\n");
                return plain.Append(")").ToString();
            }
            var skip=new bool[rows.Count,cols];var spans=new Dictionary<int,int[]>();
            foreach(var m in merges){
                Program.Check(m.Length==4&&m[0]>=0&&m[1]>=0&&m[2]>=m[0]&&m[3]>=m[1]&&m[2]<rows.Count&&m[3]<cols&&
                    !(header&&m[0]==0&&m[2]>0),"Check merged cells or clear merges.");
                for(int i=m[0];i<=m[2];i++)for(int j=m[1];j<=m[3];j++){
                    Program.Check(!skip[i,j]&&(i==m[0]&&j==m[1]||String.IsNullOrEmpty(rows[i][j])),"Only merge into empty adjacent cells.");
                    skip[i,j]=true;
                }
                spans.Add(m[0]*cols+m[1],m);
            }
            var b=new StringBuilder("#table(\n  columns: "+cols+",\n  stroke: "+(rule=="0"?"none":rule+"pt")+",\n");
            if(align!="auto")b.Append("  align: "+align+",\n");
            if(fill.Length>0)b.Append("  fill: (x, y) => if y == 0 { rgb(\"#"+fill+"\") },\n");
            for(int i=0;i<rows.Count;i++){
                bool h=i==0&&header;var cells=new List<string>();
                for(int j=0;j<cols;j++){
                    int[] m;
                    string value="[#text("+(h?"weight: \"bold\", ":"")+Program.Literal(rows[i][j]??"")+")]";
                    if(spans.TryGetValue(i*cols+j,out m))
                        value="table.cell(rowspan: "+(m[2]-i+1)+", colspan: "+(m[3]-j+1)+", "+value+")";
                    else if(skip[i,j])continue;
                    cells.Add(value);
                }
                if(cells.Count>0)b.Append("  "+(h?"table.header(":"")+String.Join(", ",cells)+(h?")":"")+",\n");
            }
            string code=Figure(b.Append(")").ToString(),caption,label);
            string state=Convert.ToBase64String(Program.Utf8.GetBytes(Writing.Json.Serialize(this)));
            Program.Check(state.Length<=1048576,"Use plain Insert table for large datasets.");
            return Start+Program.Hash(code)+" "+state+"\n"+code+"\n"+End;
        }
        // A pasted table needs no duplicate copy of its data. Read only the
        // literal subset we emit, leaving expressions and styles untouched.
        static GridEdit Plain(string s,int cursor,out int a,out int b){
            a=b=cursor;
            const string marker="#table(";
            int start=s.LastIndexOf(marker,Math.Min(s.Length-1,cursor+marker.Length-1),StringComparison.Ordinal);
            if(start<0||start>cursor||cursor-start>2097152)return null;
            var tail=new Regex(@"\n[ \t]*\)").Match(s,start,Math.Min(2097152,s.Length-start));
            if(!tail.Success||cursor>tail.Index+tail.Length)return null;
            var text=s.Substring(start,tail.Index-start);
            var head=Regex.Match(text,@"^#table\(\n[ \t]*columns: *([1-9]\d{0,2}),\n");
            if(!head.Success)return null;
            int width=int.Parse(head.Groups[1].Value);
            if(width>Tables.MaxCols)return null;
            var rows=new List<string[]>();
            var item=new Regex("\\G[ \\t\\n]+\\[#text\\((\"(?:[^\"\\\\\\r\\n]|\\\\[\"\\\\tn])*\")\\)\\],",RegexOptions.CultureInvariant,TimeSpan.FromSeconds(1));
            int at=head.Length-1;
            var json=Writing.Json;
            while(at<text.Length){
                if(rows.Count>=Tables.MaxRows||(rows.Count+1)*width>Tables.MaxCells)return null;
                var row=new string[width];
                for(int i=0;i<width;i++){
                    var cell=item.Match(text,at);
                    if(!cell.Success)return null;
                    row[i]=json.Deserialize<string>(cell.Groups[1].Value);
                    at+=cell.Length;
                }
                rows.Add(row);
            }
            if(rows.Count==0)return null;
            a=start;b=tail.Index+tail.Length;
            return new GridEdit{rows=rows,header=false};
        }
        internal static GridEdit At(string s,int cursor,out int a,out int b){
            a=b=cursor;if(s.Length==0)return null;
            int i=s.LastIndexOf(Start,Math.Min(cursor+Start.Length-1,s.Length-1),StringComparison.Ordinal);
            if(i<0||(i>0&&s[i-1]!='\n'))return Plain(s,cursor,out a,out b);
            int j=s.IndexOf("\n"+End,i,StringComparison.Ordinal);
            if(j>=0&&cursor>j+1+End.Length)return Plain(s,cursor,out a,out b);
            int k=s.IndexOf('\n',i);Program.Check(j>k&&k>=0,"Incomplete Vez table.");
            var fields=s.Substring(i+Start.Length,k-i-Start.Length).Split(' ');
            Program.Check(fields.Length==2&&fields[0]==Program.Hash(s.Substring(k+1,j-k-1)),"Table source changed. Keep the hand edits or insert a new table.");
            var grid=Writing.Json.Deserialize<GridEdit>(Program.Utf8.GetString(Convert.FromBase64String(fields[1])));
            var canonical=grid.Source();
            // Different serializers can escape the same JSON differently.
            Program.Check(canonical.Substring(canonical.IndexOf('\n'))==s.Substring(k,j+1+End.Length-k),"Table changed outside the grid. Edit the source directly.");
            a=i;b=j+1+End.Length;return grid;
        }
        internal static string Run(Writing w){
            int a,b;var model=At(w.text,w.start,out a,out b);
            if(model==null){
                int left=w.start==0?0:w.text.LastIndexOf('\n',w.start-1)+1;
                int right=w.text.IndexOf('\n',w.start);
                Program.Check(w.start==w.end && w.text.Substring(left,(right<0?w.text.Length:right)-left).Trim().Length==0,
                    w.japanese?"表の中か空行にカーソルを置いてください。手書きの式を含む表は原稿で編集してください。":"Place the caret on a blank line or inside an editable table. Edit custom expressions in the source.");
                model=new GridEdit();a=b=w.start;
            }
            using(var form=new TableForm(w.Dir,model)){
                if(form.ShowDialog()!=DialogResult.OK)return null;
                var code=form.Result;
                if(a>0&&w.text[a-1]!='\n')code="\n"+code;
                if(b==w.text.Length||w.text[b]!='\n')code+="\n";
                return w.Edit(a,b,code);
            }
        }
        internal static string Paste(Writing w){
            using(var image=Clipboard.GetImage()){
                Program.Check(image!=null,"Copy an image first.");
                string caption=Writing.Ask("Figure caption","");
                if(caption==null)return null;
                string id=Writing.Ask("Label","fig-"+DateTime.Now.ToString("yyyyMMdd-HHmmss"));
                if(id==null)return null;
                var dir=w.Resolve(w.Dir,"images");Directory.CreateDirectory(dir);
                string path=Path.Combine(dir,"figure-"+Guid.NewGuid().ToString("N").Substring(0,10)+".png");
                var code=Figure("#image("+Program.Literal(w.Relative(path))+", width: 100%)",caption,id);
                using(var f=new FileStream(path,FileMode.CreateNew))image.Save(f,ImageFormat.Png);
                return w.Insert(code);
            }
        }
    }
}
