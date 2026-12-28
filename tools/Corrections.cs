// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Linq;
using System.Text;
using System.Text.RegularExpressions;
using System.Collections.Generic;

namespace TypstTools {
    internal sealed class Formula {
        string input;int cursor;
        static readonly Dictionary<string,string> Names=new Dictionary<string,string>{
            {"infty","infinity"},{"pm","plus.minus"},{"cdot","dot.op"},{"times","times"},{"le","lt.eq"},{"ge","gt.eq"},
            {"leq","lt.eq"},{"geq","gt.eq"},{"neq","eq.not"},{"to","arrow.r"},{"rightarrow","arrow.r"},
            {"leftarrow","arrow.l"},{"partial","diff"},{"nabla","nabla"},{"int","integral"},{"prod","product"},
            {"approx","approx"},{"sum","sum"},{"dots","dots.h"},{"ldots","dots.h"},{"in","in"},{"left",""},{"right",""}};
        static readonly string[] symbols=("alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi pi rho sigma tau upsilon phi chi psi omega "+
            "Gamma Delta Theta Lambda Xi Pi Sigma Phi Psi Omega sin cos tan log ln exp lim min max det").Split(' ');
        internal static string Convert(string source){
            string s=source.Trim();
            if(s.StartsWith("$$")&&s.EndsWith("$$")&&s.Length>=4)s=s.Substring(2,s.Length-4);
            else if(s.StartsWith("$")&&s.EndsWith("$")&&s.Length>=2)s=s.Substring(1,s.Length-2);
            else if(s.StartsWith(@"\[")&&s.EndsWith(@"\]")&&s.Length>=4||s.StartsWith(@"\(")&&s.EndsWith(@"\)")&&s.Length>=4)s=s.Substring(2,s.Length-4);
            Program.Check(s.Length<=16000&&s.Length>0,"Select one short formula.");
            return new Formula{input=s}.Parse(0).Trim();
        }
        string Arg(int depth){
            while(cursor<input.Length&&Char.IsWhiteSpace(input[cursor]))cursor++;
            Program.Check(cursor<input.Length&&input[cursor]=='{',"Use braces around arguments.");
            cursor++;return Parse(depth+1).Trim();
        }
        string Parse(int depth){
            Program.Check(depth<=40,"Formula too deeply nested.");
            var output=new StringBuilder();
            while(cursor<input.Length){
                char c=input[cursor++];
                if(c=='}'){Program.Check(depth>0,"Extra closing brace.");return output.ToString();}
                if(c=='{'){output.Append("("+Parse(depth+1).Trim()+")");continue;}
                if(c!='\\'){
                    Program.Check("#@$\"%".IndexOf(c)<0,"Unsupported formula syntax.");
                    if(Char.IsLetter(c)&&output.Length>0&&Char.IsLetter(output[output.Length-1]))output.Append(' ');
                    output.Append(c);continue;
                }
                int a=cursor;while(cursor<input.Length&&Char.IsLetter(input[cursor]))cursor++;
                if(cursor==a&&cursor<input.Length&&",;:! ".Contains(input[cursor])){cursor++;output.Append(" ");continue;}
                string word=input.Substring(a,cursor-a),replacement;
                if(word=="frac"||word=="tfrac"||word=="dfrac")replacement="frac("+Arg(depth)+", "+Arg(depth)+")";
                else if(new[]{"sqrt","hat","bar","vec","dot","ddot","tilde"}.Contains(word))replacement=word+"("+Arg(depth)+")";
                else if(!Names.TryGetValue(word,out replacement)){
                    Program.Check(symbols.Contains(word),"Unsupported command: \\"+word);replacement=word;
                }
                if(output.Length>0&&Char.IsLetterOrDigit(output[output.Length-1]))output.Append(' ');
                output.Append(replacement);
                if(cursor<input.Length&&Char.IsLetterOrDigit(input[cursor]))output.Append(' ');
            }
            Program.Check(depth==0,"Missing closing brace.");return output.ToString();
        }
    }

    internal static class Corrections {
        static readonly string[] Builtins=("align assert bibliography box cite circle columns emph enum equation figure grid heading hide highlight image include import link list math numbering outline page pagebreak par place rect ref section set show stack strong sub super table text underline upper lower v block linebreak footnote raw smallcaps stroke").Split(' ');
        static int Distance(string x,string y){
            var row=Enumerable.Range(0,y.Length+1).ToArray();
            for(int i=1;i<=x.Length;i++){
                int prev=row[0];row[0]=i;
                for(int j=1;j<=y.Length;j++){
                    int old=row[j];row[j]=Math.Min(prev+(x[i-1]==y[j-1]?0:1),Math.Min(row[j],row[j-1])+1);prev=old;
                }
            }
            return row[y.Length];
        }
        internal static IEnumerable<string> Suggest(string line,int pos,IEnumerable<string> labels){
            foreach(Match m in Regex.Matches(line,@"([#@])([\w:.-]{1,100})")){
                if(pos<m.Index||pos>m.Index+m.Length)continue;
                string key=m.Groups[2].Value;
                var choices=(m.Groups[1].Value=="@"?labels:Builtins).Distinct().Where(k=>Math.Abs(k.Length-key.Length)<=2)
                    .Select(k=>new{key=k,d=Distance(key,k)}).OrderBy(k=>k.d).Take(4).ToList();
                if(choices.Any(x=>x.d==0))continue;
                foreach(var choice in choices.Where(c=>c.d<=2))
                    yield return line.Remove(m.Index+1,key.Length).Insert(m.Index+1,choice.key);
            }
            var pending=new Stack<char>();bool quoted=false;int dollar=0;
            for(int i=0;i<line.Length;i++){
                char c=line[i];if(c=='\\'){i++;continue;}
                if(c=='"')quoted=!quoted;if(quoted)continue;
                if(c=='/'&&i+1<line.Length&&line[i+1]=='/')yield break;
                if(c=='$')dollar++;
                int k="([{".IndexOf(c);if(k>=0)pending.Push(")]}"[k]);
                else if(pending.Count>0&&pending.Peek()==c)pending.Pop();
            }
            if(quoted)yield return line+"\"";
            if(dollar%2==1)yield return line+(line.TrimEnd().Length>line.LastIndexOf('$')+1&&line[line.LastIndexOf('$')+1]==' '?" $":"$");
            if(pending.Count>0)yield return line+new string(pending.ToArray());
            foreach(Match m in Regex.Matches(line,@"[α-ωΑ-Ω][A-Za-z]")){
                if(line.Take(m.Index).Count(c=>c=='$')%2==1)yield return line.Insert(m.Index+1," ");
            }
        }
        internal static string Run(Writing w,string mode){
            if(mode=="math"){
                string value=Formula.Convert(w.Selected);
                bool wrapped=w.Selected.TrimStart().StartsWith("$")||w.Selected.TrimStart().StartsWith(@"\[")||w.Selected.TrimStart().StartsWith(@"\(");
                bool block=w.Selected.TrimStart().StartsWith("$$")||w.Selected.TrimStart().StartsWith(@"\[");
                if(wrapped||w.text.Take(w.start).Count(c=>c=='$')%2==0)value=block?"$ "+value+" $":"$"+value+"$";
                return Writing.Confirm("Replace selection with\n\n"+value)?w.Insert(value):null;
            }
            int a=w.start==0?0:w.text.LastIndexOf('\n',w.start-1)+1,b=w.text.IndexOf('\n',w.start);
            if(b<0)b=w.text.Length;
            var line=w.text.Substring(a,b-a);
            var labels=w.Chapters().Values.SelectMany(s=>Regex.Matches(s,@"<([\w:.-]+)>").Cast<Match>()).Select(m=>m.Groups[1].Value);
            var suggestions=Suggest(line,w.start-a,labels).Distinct().ToList();
            if(suggestions.Count==0){Writing.Info("No safe suggestion here. Place the caret on a name or label, or try Zed code actions.");return null;}
            var choice=Writing.Pick("Replace line "+(1+w.text.Take(a).Count(c=>c=='\n')),suggestions);
            return choice!=null?w.Edit(a,b,choice):null;
        }
    }
}
