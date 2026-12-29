// SPDX-License-Identifier: GPL-3.0-or-later
// A stand-in for the update helper in a disposable installation. Do not
// link any installation, network or process-launching code into this exe.
using System;
using System.IO;

static class UpdateProbe {
    static int Main(string[] args){
        if(!File.Exists("test-installation"))return 1;
        File.AppendAllText("requests.txt",String.Join(" ",args)+"\n");
        if(args.Length==2&&args[0]=="--versions"){
            Console.WriteLine("{\"more\":true,\"items\":[{\"label\":\"Test release "+
                (args[1]=="1"?"one":"two")+"\",\"tag\":\"test\"}]}");
        }
        return 0;
    }
}
