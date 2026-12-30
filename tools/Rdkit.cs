// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Linq;
using System.Threading;

namespace TypstTools {
    internal static class Rdkit {
        const string Wheels="https://files.pythonhosted.org/packages/";
        internal const string Version="2026.09.3";
        internal const string Probe="{\"smiles\":\"CCO\",\"colors\":false}";
        internal static readonly ResearchTool Tool=new ResearchTool("rdkit","v-2026.09.3-1","Vez.Rdkit",
            new ToolPackage("https://www.python.org/ftp/python/3.14.11/python-3.14.11-embed-amd64.zip",12663205,
                "52b9775fe08eb7344068fb2ea161482cd78fdccbbe921603271cd60aaaec5964"),
            new ToolPackage(Wheels+"91/07/f8c2282e2fb5e6925e1fce7ac9dfa75b8a1050289989ab8f7032a8b3ca72/rdkit-2026.9.3-cp314-cp314-win_amd64.whl",26037040,
                "6741ffa134d2b7b43bda3ce56d42bb70dfca4583ba535757c7922da43e597713"),
            new ToolPackage(Wheels+"48/1d/aeee1f52708337ff427aefb5b69e9eb32f78c03cae4bfdaa6c3740fe0d0a/numpy-2.6.0-cp314-cp314-win_amd64.whl",14277821,
                "5b527e3b2b601d6c9cd38ff18bdc06c8a78f22d79f2c691044d0e21302c57774"),
            new ToolPackage(Wheels+"50/e2/7ad17747517e4c813dca78257d6bb593466f8231baf1384bc98d92745edb/pillow-13.0.0-cp314-cp314-win_amd64.whl",7281830,
                "f7cbb7a64e7ec664775195e4f81923bc8a93d9451b963f844e59118f63147a7a"));

        internal sealed class Result {
            public string version {get;set;}
            public string svg {get;set;}
            public string png {get;set;}
            public string[] fields {get;set;}
            internal string[] Labels(bool ja){
                return new[]{ja?"分子式":"Formula",ja?"モル質量 (g/mol)":"Molar mass (g/mol)",
                    ja?"精密質量 (Da)":"Exact mass (Da)","cLogP","TPSA (Å²)",ja?"水素結合供与体":"H-bond donors",
                    ja?"水素結合受容体":"H-bond acceptors","SMILES"};
            }
            internal string Table(bool ja){
                var rows=Labels(ja).Zip(fields,(label,value)=>"  "+Program.Literal(label)+", "+Program.Literal(value)+",");
                return "#table(columns: (auto, 1fr),\n"+String.Join("\n",rows)+"\n)";
            }
        }
        internal static Result Evaluate(string smiles,bool colors,CancellationToken token){
            string query=Writing.Json.Serialize(new {smiles,colors});
            var result=Writing.Json.Deserialize<Result>(Tool.Evaluate(query,token));
            Program.Check(result.version==Version&&result.fields.Length==8,"Unexpected RDKit response.");
            return result;
        }
    }
}
