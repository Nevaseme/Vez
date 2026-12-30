// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;

namespace TypstTools {
    internal static class ChemicalNames {
        static readonly Dictionary<string,string> names=Load();
        static Dictionary<string,string> Load(){
            var result=new Dictionary<string,string>(StringComparer.OrdinalIgnoreCase);
            using(var file=new StringReader(ResearchTool.Resource("Vez.ChemicalNames"))){
                string line;
                while((line=file.ReadLine())!=null){
                    var fields=line.Split('\t');
                    foreach(string name in fields.Skip(1))result.Add(name,fields[0]);
                }
            }
            return result;
        }
        // Fold full-width ASCII only when looking up a dictionary name.
        static string LookupKey(string input){
            if(!input.Any(c=>c=='　'||(c>='！'&&c<='～')))return input;
            return new string(input.Select(c=>c=='　'?' ':
                c>='！'&&c<='～'?(char)(c-0xfee0):c).ToArray());
        }
        internal static string[] Choices(string input){
            switch(input.Trim().ToLowerInvariant()){
                case "キシレン":case "xylene":return new[]{"o-xylene","m-xylene","p-xylene"};
                case "プロパノール":case "propanol":return new[]{"1-propanol","2-propanol"};
                default:return null;
            }
        }
        internal static string Resolve(string input){
            string key=input.Trim(),value;
            if(names.TryGetValue(LookupKey(key),out value))return value;
            Program.Check(Choices(key)==null,"Select an isomer / 異性体を選択してください。");
            return key;
        }
        internal static string SearchName(string input){
            string value;
            if(!names.TryGetValue(LookupKey(input.Trim()),out value))return input.Trim();
            using(var file=new StringReader(ResearchTool.Resource("Vez.ChemicalNames"))){
                string line;
                while((line=file.ReadLine())!=null){
                    var fields=line.Split('\t');
                    if(fields[0]==value)return fields[2];
                }
            }
            return input.Trim();
        }
        internal static string Query(string name){
            // A lookup must be one short name, never a selection of prose, code or paths.
            Program.Check(name.Length<=120&&Regex.IsMatch(name,@"\A[\p{L}0-9][\p{L}0-9 ,\(\)\-']{0,119}\z|\A\([RSDEZ0-9,+\-]+\)-[\p{L}0-9 ,\(\)\-']+\z"),
                "Enter a single name / 物質名を 1 件入力してください。");
            return "https://pubchem.ncbi.nlm.nih.gov/rest/pug/compound/name/"+Uri.EscapeDataString(name)+
                "/property/Title,MolecularFormula,SMILES,IUPACName/JSON?name_type=complete";
        }
        internal sealed class Response {
            public PropertyGroup PropertyTable {get;set;}
        }
        internal sealed class PropertyGroup {
            public Hit[] Properties {get;set;}
        }
        internal sealed class Hit {
            public long CID {get;set;}
            public string Title {get;set;}
            public string IUPACName {get;set;}
            public string MolecularFormula {get;set;}
            public string SMILES {get;set;}
            internal string Label {get{return (Title??IUPACName)+"    "+MolecularFormula+"    CID "+CID+"    "+SMILES;}}
        }
        internal static Hit[] Parse(string json){
            var data=Writing.Json.Deserialize<Response>(json);
            if(data==null||data.PropertyTable==null||data.PropertyTable.Properties==null)return new Hit[0];
            return data.PropertyTable.Properties.Where(hit=>hit!=null&&hit.CID>0&&Molecule.Valid(hit.SMILES)
                &&(hit.Title??hit.IUPACName??"").Length>0).Take(50).ToArray();
        }
        internal static async Task<Hit[]> Search(string query,CancellationToken cancel){
            using(var client=ToolPackage.Client()){
                client.Timeout=TimeSpan.FromSeconds(12);
                client.MaxResponseContentBufferSize=512*1024;
                using(var response=await client.GetAsync(Query(query),cancel).ConfigureAwait(false)){
                    if(response.StatusCode==System.Net.HttpStatusCode.NotFound)return new Hit[0];
                    response.EnsureSuccessStatusCode();
                    return Parse(await response.Content.ReadAsStringAsync().ConfigureAwait(false));
                }
            }
        }
    }
}
