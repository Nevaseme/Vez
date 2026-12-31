// SPDX-License-Identifier: GPL-3.0-or-later
// Run only generated documents in a private, never-switched Windows desktop.
// A Windows job stops only this instance and its helper processes.
using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using System.ComponentModel;

public sealed class PreviewDesktop : IDisposable {
    [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)]
    struct Startup {
        public int size;
        public string reserved,desktop,title;
        public int x,y,w,h,cols,rows,fill,flags;
        public short show,reservedCount;
        public IntPtr reservedBytes,input,output,error;
    }
    [StructLayout(LayoutKind.Sequential)] struct Info {public IntPtr process,thread; public int pid,tid;}
    delegate bool Visitor(IntPtr h,IntPtr arg);
    [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern IntPtr CreateDesktop(string name,IntPtr d,IntPtr m,uint f,uint access,IntPtr sa);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr d);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)]
    static extern bool CreateProcess(string exe,StringBuilder args,IntPtr ps,IntPtr ts,bool inherit,uint flags,IntPtr env,string cwd,ref Startup startup,out Info info);
    [DllImport("user32.dll")] static extern bool EnumDesktopWindows(IntPtr d,Visitor v,IntPtr arg);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h,StringBuilder b,int n);
    [DllImport("user32.dll")] static extern IntPtr GetLastActivePopup(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr h);
    [DllImport("user32.dll",SetLastError=true)] static extern bool PostMessage(IntPtr h,int msg,int key,int data);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h,out int pid);
    [DllImport("user32.dll",SetLastError=true)] static extern bool SetWindowPos(IntPtr h,IntPtr next,int x,int y,int w,int height,uint flags);
    [DllImport("user32.dll")] static extern uint MapVirtualKey(uint code,uint kind);
    [DllImport("kernel32.dll",SetLastError=true)] static extern IntPtr CreateJobObject(IntPtr sa,string name);
    [DllImport("kernel32.dll",SetLastError=true)] static extern bool AssignProcessToJobObject(IntPtr j,IntPtr p);
    [DllImport("kernel32.dll",SetLastError=true)] static extern bool SetInformationJobObject(IntPtr j,int type,IntPtr info,int size);
    [DllImport("kernel32.dll")] static extern uint ResumeThread(IntPtr thread);
    [DllImport("kernel32.dll")] static extern bool TerminateProcess(IntPtr h,uint code);
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h,[In,Out]int[] point);
    [DllImport("user32.dll")] static extern bool ScreenToClient(IntPtr h,[In,Out]int[] point);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h,[Out]int[] rect);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h,[Out]int[] rect);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("kernel32.dll")] static extern uint WaitForSingleObject(IntPtr handle,uint timeout);
    IntPtr desktop, job, process, window;
    public int pid;
    public PreviewDesktop(string exe,string args,string cwd) {
        try { Start(exe,args,cwd); } catch { Dispose(); throw; }
    }
    void Start(string exe,string args,string cwd){
        string name="VezClickTest"+Guid.NewGuid().ToString("N");
        desktop=CreateDesktop(name,IntPtr.Zero,IntPtr.Zero,0,0x000f01ff,IntPtr.Zero);
        if(desktop==IntPtr.Zero) throw new Win32Exception();
        job=CreateJobObject(IntPtr.Zero,null);
        if(job==IntPtr.Zero || IntPtr.Size!=8) throw new Win32Exception();
        IntPtr limits=Marshal.AllocHGlobal(144);
        try{
            Marshal.Copy(new byte[144],0,limits,144);
            Marshal.WriteInt32(limits,16,0x2000);
            if(!SetInformationJobObject(job,9,limits,144)) throw new Win32Exception();
        }finally{Marshal.FreeHGlobal(limits);}
        var startup = new Startup{size=Marshal.SizeOf<Startup>(),desktop=name};
        Info info;
        if(!CreateProcess(exe,new StringBuilder("\""+exe+"\" "+args),IntPtr.Zero,IntPtr.Zero,false,4,IntPtr.Zero,cwd,ref startup,out info)) throw new Win32Exception();
        try{
            if(!AssignProcessToJobObject(job,info.process)){
                var error=new Win32Exception();
                TerminateProcess(info.process,1);
                throw error;
            }
            pid=info.pid;
            if(ResumeThread(info.thread)==uint.MaxValue) throw new Win32Exception();
            process=info.process;
        } finally {CloseHandle(info.thread);if(process==IntPtr.Zero)CloseHandle(info.process);}
    }
    public bool WaitForExit(uint timeoutMs){return WaitForSingleObject(process,timeoutMs)==0;}
    [DllImport("kernel32.dll",SetLastError=true)] static extern bool GetExitCodeProcess(IntPtr process,out uint code);
    public void WaitForCommand(){
        if(!WaitForExit(70000))throw new TimeoutException("CLI request timed out");
        if(!GetExitCodeProcess(process,out uint code))throw new Win32Exception();
        if(code!=0)throw new Exception("CLI exit "+code);
    }
    // A CLI launch creates a separate editor process on this private desktop.
    public IntPtr LaunchedWindow(string title){
        window=IntPtr.Zero;
        EnumDesktopWindows(desktop,(h,a)=>{
            if(IsWindowVisible(h)&&Title(h).Contains(title))window=h;
            return window==IntPtr.Zero;
        },IntPtr.Zero);
        return window;
    }
    public void CheckAlive(string step){
        if(WaitForSingleObject(process,0)!=258)throw new Exception("Vez exited during "+step+" (PID "+pid+").");
    }
    public IntPtr Editor(){return Editor("main.typ");}
    public IntPtr Editor(string title){
        window=IntPtr.Zero;
        EnumDesktopWindows(desktop,(h,a)=>{
            int found;GetWindowThreadProcessId(h,out found);
            if(found==pid&&IsWindowVisible(h)&&Title(h).Contains(title))window=h;
            return window==IntPtr.Zero;
        },IntPtr.Zero);
        return window;
    }
    static string Title(IntPtr h){
        var text=new StringBuilder(240);GetWindowText(h,text,text.Capacity);return text.ToString();
    }
    public string Titles(){
        var result=new StringBuilder();
        EnumDesktopWindows(desktop,(h,a)=>{
            if(IsWindowVisible(h))result.Append(Title(h)).Append(" | ");
            return true;
        },IntPtr.Zero);
        return result.ToString();
    }
    public IntPtr[] EditorWindows(){
        var list=new System.Collections.Generic.List<IntPtr>();
        EnumDesktopWindows(desktop,(h,a)=>{
            int owner;
            if(GetWindowThreadProcessId(h,out owner)!=0&&owner==pid&&IsWindowVisible(h)&&Title(h).Length>0)
                list.Add(h);
            return true;
        },IntPtr.Zero);
        return list.ToArray();
    }
    public void UseEditorWindow(IntPtr handle){
        int owner;
        if(handle==IntPtr.Zero||GetWindowThreadProcessId(handle,out owner)==0||owner!=pid||!IsWindowVisible(handle))
            throw new Exception("The requested editor window is not available.");
        window=handle;
    }
    public IntPtr Dialog(string title){
        IntPtr dialog=IntPtr.Zero;
        EnumDesktopWindows(desktop,(h,a)=>{
            int found;GetWindowThreadProcessId(h,out found);
            if(found!=pid&&IsWindowVisible(h)){
                string actual=Title(h);
                if(actual==title||actual==title+"  \u2014  Vez")dialog=h;
            }
            return dialog==IntPtr.Zero;
        },IntPtr.Zero);
        return dialog;
    }
    public Process DialogProcess(IntPtr dialog){
        int id;
        if(GetWindowThreadProcessId(dialog,out id)==0 || id==pid)throw new Exception("Tool dialog closed unexpectedly");
        var tool=Process.GetProcessById(id);
        // Keep a handle open to inspect the exit code after closing the dialog.
        _=tool.Handle;
        return tool;
    }
    public IntPtr FilePicker(IntPtr owner){
        var popup=GetLastActivePopup(owner);
        return !IsWindowEnabled(owner)&&popup!=owner&&IsWindowVisible(popup)?popup:IntPtr.Zero;
    }
    public IntPtr Popup(){return FilePicker(window);}
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr h, Visitor visitor, IntPtr arg);
    [DllImport("user32.dll")] static extern int GetDlgCtrlID(IntPtr h);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h,StringBuilder name,int length);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)]
    static extern IntPtr SendMessageTimeout(IntPtr h,uint msg,IntPtr w,string text,int flags,int timeout,out IntPtr result);
    public bool ChooseReport(string file){
        var dialog=Popup();
        if(dialog==IntPtr.Zero || GetWindowThreadProcessId(dialog,out var owner)==0 || owner!=pid)return false;
        IntPtr edit=IntPtr.Zero,button=IntPtr.Zero;
        EnumChildWindows(dialog,(h,a)=>{
            if(!IsWindowVisible(h))return true;
            var name=new StringBuilder(100);
            GetClassName(h,name,name.Capacity);
            if(name.ToString()=="Edit" && (GetDlgCtrlID(h)==1148 || GetDlgCtrlID(h)==1001))edit=h;
            if(name.ToString()=="Button" && GetDlgCtrlID(h)==1)button=h;
            return true;
        },IntPtr.Zero);
        if(edit==IntPtr.Zero || button==IntPtr.Zero)return false;
        if(SendMessageTimeout(edit,12,IntPtr.Zero,file,2,1500,out var ok)==IntPtr.Zero || ok==IntPtr.Zero)return false;
        ClickPromptButton(button);
        return true;
    }
    public bool Enabled(IntPtr h){return IsWindowEnabled(h);}
    public void ClickPromptButton(IntPtr button){
        int owner;
        if(button==IntPtr.Zero||GetWindowThreadProcessId(button,out owner)==0||owner!=pid)
            throw new Exception("Not a prompt from the test editor");
        if(!PostMessage(button,0x00F5,0,0))throw new Win32Exception(); // BM_CLICK
    }
    public void CloseDialog(IntPtr h){
        if(!PostMessage(h,0x10,0,0))throw new Win32Exception();
    }
    public void Resize(int width,int height){
        if(!SetWindowPos(window,IntPtr.Zero,0,0,width,height,0x0014))throw new Win32Exception();
    }
    public void Key(int code){
        int scan=(int)MapVirtualKey((uint)code,0)<<16;
        if(!PostMessage(window,0x100,code,scan|1)||!PostMessage(window,0x101,code,scan|-1073741823))
            throw new Win32Exception();
    }
    // Windows can constrain SetWindowPos to the desktop size. Measure
    // the actual viewport before trying to force a fresh GPUI layout.
    public int[] WindowSize(){
        var r=new int[4];
        if(!GetWindowRect(window,r))throw new Win32Exception();
        return new[]{r[2]-r[0],r[3]-r[1]};
    }
    public int[] ClientSize(){
        var r=new int[4];
        if(!GetClientRect(window,r))throw new Win32Exception();
        return new[]{r[2],r[3]};
    }
    public int ScreenBottom(){
        var pt=new[]{0,ClientSize()[1]};
        if(!ClientToScreen(window,pt))throw new Win32Exception();
        return pt[1];
    }
    public void Scroll(int x,int y,int direction){
        var pt=new[]{x,y};
        if(!ScreenToClient(window,pt))throw new Win32Exception();
        if(!PostMessage(window,0x200,0,(pt[1]<<16)|(pt[0]&65535))||
           !PostMessage(window,0x20A,(-3*direction*120)<<16,(y<<16)|(x&65535)))
            throw new Win32Exception();
    }
    public void Click(int x,int y){
        var pt=new[]{x,y};
        if(!ScreenToClient(window,pt))throw new Win32Exception();
        ClickClient(pt[0],pt[1]);
    }
    void ClickClient(int x,int y){
        int point=(y<<16)|(x&65535);
        if(!PostMessage(window,0x200,0,point)||!PostMessage(window,0x201,1,point)||!PostMessage(window,0x202,0,point))
            throw new Win32Exception();
    }
    public void Dispose(){
        if(job!=IntPtr.Zero){CloseHandle(job);job=IntPtr.Zero;}
        if(process!=IntPtr.Zero){WaitForSingleObject(process,5000);CloseHandle(process);process=IntPtr.Zero;}
        if(desktop!=IntPtr.Zero){CloseDesktop(desktop);desktop=IntPtr.Zero;}
    }
}
