// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Windows.Forms;
using Microsoft.Win32;

// Keep native menus, keyboard navigation and the system high-contrast renderer.
internal sealed class MenuRenderer:ToolStripProfessionalRenderer {
    sealed class Palette:ProfessionalColorTable {
        readonly ManagerWindow window;
        internal Palette(ManagerWindow w){window=w;}
        public override Color ToolStripDropDownBackground{get{return window.Surface;}}
        public override Color MenuBorder{get{return window.Line;}}
        public override Color MenuItemBorder{get{return window.Hover;}}
        public override Color MenuItemSelected{get{return window.Hover;}}
        public override Color SeparatorDark{get{return window.Line;}}
        public override Color SeparatorLight{get{return window.Surface;}}
    }
    readonly ManagerWindow window;
    internal MenuRenderer(ManagerWindow w):base(new Palette(w)){window=w;RoundedEdges=false;}
    protected override void OnRenderArrow(ToolStripArrowRenderEventArgs e){
        e.ArrowColor=window.Ink;
        base.OnRenderArrow(e);
    }
}

internal class ManagerWindow : Form {
    internal readonly float ScaleFactor;
    internal int Px(int n){return (int)Math.Round(n*ScaleFactor);}
    internal Rectangle Box(int x,int y,int w,int h){return Rectangle.FromLTRB(Px(x),Px(y),Px(x+w),Px(y+h));}
    internal readonly Font Small,Heading,Strong,Arrow;
    internal readonly Color Ink,Muted,Line,Surface,Accent,OnAccent,Hover,Error;
    internal readonly bool Contrast,Dark;

    [System.Runtime.InteropServices.DllImport("dwmapi.dll")]
    static extern int DwmSetWindowAttribute(IntPtr hwnd,int attribute,ref int value,int size);

    internal ManagerWindow(Size designSize=default(Size)){
        AutoScaleMode=AutoScaleMode.None;
        using(var g=Graphics.FromHwnd(IntPtr.Zero))ScaleFactor=g.DpiX/96f;
        if(!designSize.IsEmpty){
            var area=Screen.PrimaryScreen.WorkingArea;
            var border=SystemInformation.FixedFrameBorderSize;
            var available=new Size(area.Width-2*border.Width,area.Height-SystemInformation.CaptionHeight-2*border.Height);
            ScaleFactor=Math.Min(ScaleFactor,Math.Min((float)available.Width/designSize.Width,
                (float)available.Height/designSize.Height));
        }
        Contrast=SystemInformation.HighContrast;
        try{
            Dark=!Contrast && (int)Registry.GetValue(
                @"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize","AppsUseLightTheme",1)==0;
        }catch(Exception){Dark=false;}
#if TEST
        var mode=Environment.GetEnvironmentVariable("ZTM_UI_THEME");
        if(mode!=null){Contrast=mode=="contrast";Dark=mode=="dark";}
        int scale;
        if(int.TryParse(Environment.GetEnvironmentVariable("ZTM_UI_PERCENT"),out scale)&&scale>=100&&scale<=250)
            ScaleFactor=scale/100f;
#endif
        Ink=Tone(0x182225,0xf5f6f7,SystemColors.WindowText);
        Muted=Tone(0x515d63,0xb8bfc4,SystemColors.WindowText);
        Surface=Tone(0xffffff,0x2c2f32,SystemColors.Window);
        Line=Tone(0xdce1e4,0x414549,SystemColors.WindowText);
        Accent=Tone(0x00695e,0x70ddc5,SystemColors.Highlight);
        OnAccent=Tone(0xffffff,0x072d28,SystemColors.HighlightText);
        Hover=Tone(0xe6edee,0x404548,SystemColors.Control);
        Error=Tone(0xa72b23,0xffb4aa,SystemColors.WindowText);
        BackColor=Tone(0xf5f7f8,0x1e2022,SystemColors.Window);
        ForeColor=Ink;
        string family=I18n.English?"Segoe UI":"Yu Gothic UI";
        Font=new Font(family,14*ScaleFactor,GraphicsUnit.Pixel);
        Small=new Font(family,12.5f*ScaleFactor,GraphicsUnit.Pixel);
        Heading=new Font(I18n.English?"Segoe UI Semibold":family,21*ScaleFactor,
            I18n.English?FontStyle.Regular:FontStyle.Bold,GraphicsUnit.Pixel);
        Strong=new Font(I18n.English?"Segoe UI Semibold":family,14*ScaleFactor,
            I18n.English?FontStyle.Regular:FontStyle.Bold,GraphicsUnit.Pixel);
        Arrow=new Font("Segoe MDL2 Assets",12*ScaleFactor,GraphicsUnit.Pixel);
        DoubleBuffered=true;
        MaximizeBox=false;
        Icon=Icon.ExtractAssociatedIcon(Application.ExecutablePath);
    }
    protected override void OnHandleCreated(EventArgs e){
        base.OnHandleCreated(e);
        if(Dark){int on=1;DwmSetWindowAttribute(Handle,20,ref on,4);}
    }
    protected override void Dispose(bool disposing){
        base.Dispose(disposing);
        if(disposing){Small.Dispose();Heading.Dispose();Strong.Dispose();Arrow.Dispose();}
    }
    Color Tone(int light,int dark,Color hc){return Contrast?hc:Color.FromArgb((Dark?dark:light)|unchecked((int)0xff000000));}

    internal T Place<T>(T c,int x,int y,int w,int h) where T:Control{
        c.Bounds=Box(x,y,w,h);
        c.TabIndex=Controls.Count;
        Controls.Add(c);
        return c;
    }
    internal void Round(Graphics g,Rectangle box,int radius,Color fill,Color edge){
        int d=Math.Min(Px(radius)*2,box.Height-1);
        box.Width--;box.Height--;
        using(var shape=new GraphicsPath()){
            shape.AddArc(box.Left,box.Top,d,d,180,90);
            shape.AddArc(box.Right-d,box.Top,d,d,270,90);
            shape.AddArc(box.Right-d,box.Bottom-d,d,d,0,90);
            shape.AddArc(box.Left,box.Bottom-d,d,d,90,90);
            shape.CloseFigure();
            var old=g.SmoothingMode;
            g.SmoothingMode=SmoothingMode.AntiAlias;
            using(var b=new SolidBrush(fill))g.FillPath(b,shape);
            using(var p=new Pen(edge))g.DrawPath(p,shape);
            g.SmoothingMode=old;
        }
    }
    internal static void Draw(Graphics g,string text,Font font,Rectangle bounds,Color color,TextFormatFlags align){
        TextRenderer.DrawText(g,text,font,bounds,color,align|TextFormatFlags.VerticalCenter|
            TextFormatFlags.SingleLine|TextFormatFlags.NoPrefix|TextFormatFlags.NoPadding|TextFormatFlags.EndEllipsis);
    }
    internal enum Kind{Normal,Primary,Quiet}
    internal sealed class Command : Button {
        readonly ManagerWindow ui;
        readonly Kind kind;
        readonly string glyph;
        internal Command(ManagerWindow owner,string label,Kind style=Kind.Normal,string icon=null){
            ui=owner;kind=style;glyph=icon;Text=label;
            FlatStyle=FlatStyle.Flat;FlatAppearance.BorderSize=0;
            UseMnemonic=false;UseVisualStyleBackColor=false;
            Cursor=Cursors.Hand;DoubleBuffered=true;
        }
        protected override void OnPaint(PaintEventArgs e){
            var g=e.Graphics;
            // Owner-drawn buttons may inherit a buffer used for another control.
            // Always replace the entire background, including the rounded corners.
            g.Clear(BackColor);
            bool strong=kind==Kind.Primary&&Enabled;
            bool quiet=kind==Kind.Quiet;
            bool hover=Enabled&&ClientRectangle.Contains(PointToClient(Cursor.Position));
            Color bg=strong?ui.Accent:quiet?BackColor:ui.Surface;
            Color fg=strong?ui.OnAccent:Enabled?(quiet?ui.Accent:ui.Ink):SystemColors.GrayText;
            if(!ui.Contrast&&hover)
                bg=strong?ControlPaint.Dark(bg,Capture ? .16f : .04f):Capture?ui.Line:ui.Hover;
            if(!quiet||hover)ui.Round(g,ClientRectangle,6,bg,strong||quiet?bg:ui.Line);
            var rect=ClientRectangle;
            if(glyph!=null)rect.Width-=ui.Px(22);
            Draw(g,Text,Font,rect,fg,TextFormatFlags.HorizontalCenter);
            if(glyph!=null){
                var icon=new Rectangle(Width-ui.Px(32),0,ui.Px(16),Height);
                Draw(g,glyph,ui.Arrow,icon,fg,TextFormatFlags.HorizontalCenter);
            }
            if(Focused&&ShowFocusCues)ControlPaint.DrawFocusRectangle(g,Rectangle.Inflate(ClientRectangle,-3,-3),fg,bg);
        }
    }

    // Native checkbox semantics keep Tab, Space and screen reader support.
    internal sealed class UpdateSwitch : CheckBox {
        readonly ManagerWindow ui;
        internal UpdateSwitch(ManagerWindow owner){
            ui=owner;BackColor=ui.Surface;Cursor=Cursors.Hand;DoubleBuffered=true;
            AutoSize=false;UseMnemonic=false;
            AccessibleName=Text=I18n.T("自動更新","Automatic updates");
            AccessibleDescription=I18n.T("起動時と、その後6時間ごとに更新を確認します。","Check on launch and every 6 hours while running.");
        }
        protected override void OnPaint(PaintEventArgs e){
            var g=e.Graphics;
            Color fg=Enabled?ui.Ink:SystemColors.GrayText;
            Color muted=Enabled?ui.Muted:fg;
            bool hover=Enabled&&!ui.Contrast&&ClientRectangle.Contains(PointToClient(Cursor.Position));
            Color bg=hover?ui.Hover:BackColor;
            g.Clear(BackColor);
            if(hover)ui.Round(g,Rectangle.Inflate(ClientRectangle,-ui.Px(5),-ui.Px(2)),5,bg,bg);
            Color fill=Checked?(Enabled?ui.Accent:SystemColors.GrayText):bg;
            Draw(g,Text,ui.Strong,ui.Box(8,6,330,21),fg,TextFormatFlags.Left);
            Draw(g,AccessibleDescription,ui.Small,ui.Box(8,28,352,20),muted,TextFormatFlags.Left);
            Draw(g,Checked?I18n.T("オン","On"):I18n.T("オフ","Off"),Font,
                ui.Box(377,0,59,54),muted,TextFormatFlags.Right);
            ui.Round(g,ui.Box(448,17,40,20),10,fill,Checked?fill:muted);
            g.SmoothingMode=SmoothingMode.AntiAlias;
            using(var b=new SolidBrush(Checked?ui.OnAccent:fg))
                g.FillEllipse(b,ui.Box(Checked?472:452,21,12,12));
            if(Focused&&ShowFocusCues)ControlPaint.DrawFocusRectangle(g,Rectangle.Inflate(ClientRectangle,-3,-3),fg,bg);
        }
    }
}
