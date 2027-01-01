using System;
using System.IO;
using System.Linq;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Threading;
using Windows.Globalization;
using Windows.Media.Ocr;
using Windows.Graphics.Imaging;
using Windows.Storage.Streams;

// Adapted from the IBM desktop worker. Runs only in the signed-in user process.
public class CollectorLeiGod {
    [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] static extern bool ShowWindowAsync(IntPtr h, int cmd);
    [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr h, IntPtr dest, uint flags);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, out Rectangle rect);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out int pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool EnumWindows(Callback cb, IntPtr arg);
    [DllImport("user32.dll")] static extern int GetClassName(IntPtr h, System.Text.StringBuilder text, int n);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    delegate bool Callback(IntPtr h, IntPtr arg);
    static IntPtr win;
    static int owner;

    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern IntPtr OpenInputDesktop(uint flags,bool inherit,uint access);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr desktop);
    [StructLayout(LayoutKind.Sequential)]
    struct LastInput { public uint size,time; }
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LastInput input);
    static uint InputTime() {
        var input=new LastInput { size=8 };
        if(!GetLastInputInfo(ref input))throw new InvalidOperationException();
        return input.time;
    }
    static uint lastInput;
    static volatile bool done;
    static IntPtr previous;
    // Electron may activate itself even after a nonactivating show. Never override a
    // switch to another app. Do not log foreground window titles or process names.
    static void Guard(string folder) {
        while(!done) {
            if(InputTime()!=lastInput)return;
            var current=GetForegroundWindow();
            if(current!=IntPtr.Zero && current!=previous) {
                int pid;
                GetWindowThreadProcessId(current,out pid);
                try {
                    using(var p=Process.GetProcessById(pid)){
                        bool ours=(p.ProcessName=="leigod" || p.ProcessName=="leigod_launcher") &&
                            String.Equals(Path.GetDirectoryName(p.MainModule.FileName),folder,StringComparison.OrdinalIgnoreCase);
                        if(!ours) previous=current;
                        else if(previous!=IntPtr.Zero && IsWindowVisible(previous) && !IsIconic(previous)
                                && GetForegroundWindow()==current) {
                            SetForegroundWindow(previous);
                        }
                    }
                } catch(Exception) { }
            }
            Thread.Sleep(30);
        }
    }
    static Point clockPoint;
    static bool dimmed;
    static bool BrightClock(Bitmap image) {
        int bright=0;
        for(int y=0;y<image.Height/15;y+=2)
            for(int x=image.Width*3/5;x<image.Width*9/10;x+=2) {
                var c=image.GetPixel(x,y);
                if(c.R>195 && c.G>195 && c.B>195) bright++;
            }
        return bright>image.Width*image.Height/5000;
    }
    // Locate the red time control in the title bar, then OCR a high-contrast copy.
    static Point PauseControl(Bitmap image) {
        int height=image.Height/15;
        int width=image.Width;
        int left=width,right=0,top=height,bottom=0;
        for (int y=0;y<height;y+=2) for(int x=width*3/5;x<width*9/10;x+=2) {
            Color p=image.GetPixel(x,y);
            if (p.R>175 && p.G<100 && p.B<110) {
                left=Math.Min(x,left);right=Math.Max(x,right);
                top=Math.Min(y,top);bottom=Math.Max(y,bottom);
            }
        }
        if(right-left<45 || bottom-top<16 || right-left>width/7 ||
           (right-left)<(bottom-top)*2 || (right-left)>(bottom-top)*4)return Point.Empty;
        var box=new Rectangle(left,top,right-left+1,bottom-top+1);
        if(ContrastText(image,box)=="暂停时长")return new Point((left+right)/2,(top+bottom)/2);
        return Point.Empty;
    }
    static string ContrastText(Bitmap image, Rectangle box) {
        using(var crop=new Bitmap(box.Width*3+48,box.Height*3+48,PixelFormat.Format32bppRgb)){
            using(var g=Graphics.FromImage(crop)){
                g.Clear(Color.White);
                g.DrawImage(image,new Rectangle(24,24,box.Width*3,box.Height*3),box,GraphicsUnit.Pixel);
            }
            for(int y=24;y<crop.Height-24;y++)for(int x=24;x<crop.Width-24;x++){
                var c=crop.GetPixel(x,y);
                crop.SetPixel(x,y,c.G>145 && c.B>145 ? Color.Black : Color.White);
            }
            return Normalize(Recognize(crop).Text);
        }
    }
    static OcrResult Read(bool timer=false) {
        Rectangle r;
        int pid;
        GetWindowThreadProcessId(win, out pid);
        if (pid != owner || !GetClientRect(win, out r) || r.Width < 700 || r.Height < 400 ||
            r.Width > 4096 || r.Height > 3000) throw new InvalidOperationException();
        using (var bitmap = new Bitmap(r.Width, r.Height, PixelFormat.Format32bppRgb)) {
            using (var g = Graphics.FromImage(bitmap)) {
                var h = g.GetHdc();
                bool ok = PrintWindow(win,h,3);
                g.ReleaseHdc(h);
                if (!ok) throw new InvalidOperationException();
            }
            if(timer){
                timerBox=GameClockBox(bitmap);
                croppedSeconds=timerBox.IsEmpty ? -1 : ElapsedSeconds(ContrastText(bitmap,timerBox));
                return Recognize(bitmap);
            }
            clockPoint=PauseControl(bitmap);
            dimmed=clockPoint.IsEmpty && !BrightClock(bitmap);
            return Recognize(bitmap);
        }
    }
    static OcrResult Recognize(Bitmap bitmap) {
        var r=new Rectangle(0,0,bitmap.Width,bitmap.Height);
        using(var writer=new DataWriter()){
            var pixels = bitmap.LockBits(r,ImageLockMode.ReadOnly,PixelFormat.Format32bppRgb);
            byte[] bytes = new byte[pixels.Stride * r.Height];
            Marshal.Copy(pixels.Scan0,bytes,0,bytes.Length);
            bitmap.UnlockBits(pixels);
            writer.WriteBytes(bytes);
            using (var image = SoftwareBitmap.CreateCopyFromBuffer(writer.DetachBuffer(), BitmapPixelFormat.Bgra8,
                    r.Width,r.Height,BitmapAlphaMode.Ignore)) {
                var engine = OcrEngine.TryCreateFromLanguage(new Language("zh-Hans-CN"));
                var op=engine.RecognizeAsync(image);
                for(int i=0;i<100 && op.Status==Windows.Foundation.AsyncStatus.Started;i++) Thread.Sleep(50);
                return op.GetResults();
            }
        }
    }
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, int msg, IntPtr w, IntPtr l);
    [DllImport("kernel32.dll")] static extern uint WTSGetActiveConsoleSessionId();
    static bool Idle() {
        if (Process.GetCurrentProcess().SessionId!=WTSGetActiveConsoleSessionId() ||
            Process.GetProcessesByName("TslGame").Length!=0) return false;
        using(var apps=Microsoft.Win32.Registry.CurrentUser.OpenSubKey(@"Software\Valve\Steam\Apps")) {
            if(apps==null)return false;
            foreach(var id in apps.GetSubKeyNames())using(var app=apps.OpenSubKey(id)){
                if (app!=null && Convert.ToInt32(app.GetValue("Running",0))!=0) return false;
            }
        }
        return true;
    }
    static string[] titles;
    static string Normalize(string value) {return value.Replace(" ","").Trim();}
    static Point Center(OcrLine line) {
        var first=line.Words.First().BoundingRect;
        var last=line.Words.Last().BoundingRect;
        return new Point((int)((first.X+last.Right)/2),(int)((first.Y+last.Bottom)/2));
    }
    static Rectangle bounds;
    static bool HasLabel(OcrResult data, string text, bool clock) {
        return data.Lines.Any(line=>{
            if(clock) {
                // OCR may merge the remaining balance and the button into one line.
                var words=line.Words;
                for(int i=0;i<words.Count;i++) {
                    var first=words[i].BoundingRect;
                    if(first.X<bounds.Width*.55 || first.Y>bounds.Height*.065)continue;
                    string label="";
                    for(int j=i;j<words.Count && label.Length<text.Length;j++) {
                        var box=words[j].BoundingRect;
                        if(box.Right>bounds.Width*.95 || box.Bottom>bounds.Height*.08)break;
                        label+=Normalize(words[j].Text);
                        if(label==text)return true;
                    }
                }
                return false;
            }
            if(Normalize(line.Text)!=text)return false;
            var p=Center(line);
            double x=(double)p.X/bounds.Width, y=(double)p.Y/bounds.Height;
            return x>.2 && x<.45 && y>.3 && y<.78;
        });
    }
    // The game-specific elapsed timer counts up. The account balance in the
    // title bar counts down even without the requested game being accelerated.
    static int ElapsedSeconds(string text) {
        string value=Normalize(text).Replace('：',':');
        if(value.Length!=8 || value[2]!=':' || value[5]!=':')return -1;
        for(int i=0;i<8;i++)if(i!=2 && i!=5 && (value[i]<'0' || value[i]>'9'))return -1;
        if(value[3]>'5' || value[6]>'5')return -1;
        return int.Parse(value.Substring(0,2))*3600 + int.Parse(value.Substring(3,2))*60 + int.Parse(value.Substring(6));
    }
    static bool Advanced(int first,int second,double elapsed) {
        return first>=0 && second>first && elapsed>=1 && elapsed<8 && Math.Abs(second-first-elapsed)<1.5;
    }
    static string timerFailure;
    static int croppedSeconds;
    static Rectangle timerBox;
    static Rectangle GameClockBox(Bitmap image) {
        int w=image.Width,h=image.Height;
        int left=w,top=h,right=0,bottom=0,count=0;
        for(int y=h*45/100;y<h*63/100;y+=2)for(int x=w*19/100;x<w*40/100;x+=2){
            var p=image.GetPixel(x,y);
            if(p.R<175 || p.R-p.G<95 || p.R-p.B<65)continue;
            left=Math.Min(left,x); right=Math.Max(right,x);
            top=Math.Min(top,y); bottom=Math.Max(bottom,y); count++;
        }
        int width=right-left+1,height=bottom-top+1;
        if(width<w*.12 || width>w*.21 || height<h*.04 || height>h*.095 ||
           width<height*3 || width>height*6 || count*4<width*height*.72)return Rectangle.Empty;
        return new Rectangle(left,top,width,height);
    }
    static bool GameHeader(OcrResult data) {
        foreach(var line in data.Lines){
            var point=Center(line);
            if(point.X<bounds.Width*.25 || point.X>bounds.Width*.70 ||
               point.Y<bounds.Height*.08 || point.Y>bounds.Height*.20)continue;
            string text=Normalize(line.Text);
            foreach(string name in titles){
                var title=Normalize(name);
                if(title.Length!=0 && (text==title || text==title+"Steam/Epic"))return true;
            }
        }
        return false;
    }
    static int TimerSample(out int crop) {
        crop=-1;
        Rectangle current;
        timerFailure="window_unavailable";
        if(!GetClientRect(win,out current) || current!=bounds || IsIconic(win) || !IsWindowVisible(win))return -1;
        timerFailure="capture_failed";
        var data=Read(true);
        if(timerBox.IsEmpty){timerFailure="timer_missing";return -1;}
        if(!GameHeader(data)){timerFailure="title_unverified";return -1;}
        timerFailure="timer_unreadable";
        int found=-1;
        foreach(var line in data.Lines) {
            if(!timerBox.Contains(Center(line)))continue;
            int seconds=ElapsedSeconds(line.Text);
            if(seconds<0)continue;
            if(found>=0)return -1;
            found=seconds;
        }
        crop=croppedSeconds;
        return found;
    }
    static bool TimerAdvanced() {
        try {
            var elapsed=Stopwatch.StartNew();
            int firstCrop, secondCrop;
            int first=TimerSample(out firstCrop);
            if(first<0 && firstCrop<0)return false;
            var box=timerBox;
            Thread.Sleep(1350);
            double interval=elapsed.Elapsed.TotalSeconds;
            int second=TimerSample(out secondCrop);
            if(second<0 && secondCrop<0)return false;
            timerFailure="timer_unstable";
            var matches=Targets();
            // Compare like with like: magnification can systematically change a digit.
            return matches.Count==1 && matches[0]==win && box==timerBox &&
                (Advanced(first,second,interval) || Advanced(firstCrop,secondCrop,interval));
        } catch(Exception) {return false;}
    }
    // Read-only: no activation, restore, input or changes to the selected game.
    public static string ConfirmTimer(string file, int[] processes, string[] names) {
        try {
            if(names.Length==0 || Process.GetCurrentProcess().SessionId!=WTSGetActiveConsoleSessionId())return "no_session_evidence";
            SetProcessDPIAware();
            ids=processes;
            client=file;
            titles=names;
            var targets=Targets();
            if(targets.Count!=1)return "window_unavailable";
            win=targets[0];
            GetWindowThreadProcessId(win,out owner);
            if(!ids.Contains(owner) || !GetClientRect(win,out bounds) || IsIconic(win))return "window_unavailable";
            return TimerAdvanced() ? "accelerated" : (timerFailure ?? "no_session_evidence");
        } catch(Exception) {return "status_unavailable";}
    }
    // Pause has no known URI. Only a stable control on the verified game may be clicked.
    static Point PausePoint() {
        var data=Read();
        if(dimmed || !GameHeader(data) || HasLabel(data,"开启时长",true) ||
           HasLabel(data,"开始加速",false))return Point.Empty;
        return clockPoint;
    }
    static void CheckWindow() {
        if(!Idle() || InputTime()!=lastInput)throw new InvalidOperationException();
        int pid;
        Rectangle current;
        GetWindowThreadProcessId(win,out pid);
        var desktop=OpenInputDesktop(0,false,1);
        if(desktop==IntPtr.Zero)throw new InvalidOperationException();
        CloseDesktop(desktop);
        var matches=Targets();
        if(matches.Count!=1 || matches[0]!=win || pid!=owner || IsIconic(win) || !IsWindowVisible(win) || !GetClientRect(win,out current) ||
           bounds!=current) throw new InvalidOperationException();
        if(InputTime()!=lastInput)throw new InvalidOperationException();
    }
    static bool Paused() {
        var data=Read();
        return !dimmed && clockPoint.IsEmpty && HasLabel(data,"开启时长",true) && !HasLabel(data,"暂停时长",true);
    }
    static string CheckedExit(bool close) {
        // A native acknowledgement can arrive before the title bar repaints.
        for(int i=0;!Paused();i++) {
            if(dimmed)return "obstructed";
            if(!clockPoint.IsEmpty || i==3)return "pause_required";
            Thread.Sleep(350);
        }
        Thread.Sleep(250);
        if(!Paused())return "unsafe_or_changed";
        CheckWindow();
        if(!close)return "already_paused";
        return PostMessage(win,0x0010,IntPtr.Zero,IntPtr.Zero) ? "close_sent" : "paused_exit_unconfirmed";
    }
    static string Pause() {
        var first=PausePoint();
        if(first.IsEmpty)return dimmed ? "obstructed" : "needs_attention";
        Thread.Sleep(200);
        if(PausePoint()!=first)return "unsafe_or_changed";
        CheckWindow();
        var pos=(IntPtr)((first.Y<<16)|first.X);
        if(!PostMessage(win,512,IntPtr.Zero,pos) || !PostMessage(win,513,(IntPtr)1,pos) ||
           !PostMessage(win,514,IntPtr.Zero,pos))throw new InvalidOperationException();
        // From here on the click has been delivered. Never toggle again.
        try {
            Thread.Sleep(1350);
            for(int i=0;i<4;i++) {
                if(Paused())return "pause_verified";
                Thread.Sleep(400);
            }
        } catch(Exception) { /* The native receipt can still confirm this action. */ }
        return "pause_sent";
    }

    // A read-only query can inspect an elevated client's identity and start time
    // without requesting any rights to control it.
    [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access,bool inherit,int pid);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32.dll",CharSet=CharSet.Unicode)]
    static extern bool QueryFullProcessImageName(IntPtr handle,int flags,System.Text.StringBuilder path,ref int length);
    [DllImport("kernel32.dll")] static extern bool GetProcessTimes(IntPtr handle,out long created,out long exit,out long kernel,out long user);
    public static DateTime VerifiedStart(int pid,string file) {
        IntPtr handle=OpenProcess(0x1000,false,pid);
        if(handle==IntPtr.Zero) throw new InvalidOperationException();
        try {
            long created,exit,kernel,user;
            int size=32768;
            var path=new System.Text.StringBuilder(size);
            if(!QueryFullProcessImageName(handle,0,path,ref size) ||
               !String.Equals(path.ToString(),file,StringComparison.OrdinalIgnoreCase) ||
               !GetProcessTimes(handle,out created,out exit,out kernel,out user) || exit!=0)
                throw new InvalidOperationException();
            return DateTime.FromFileTime(created);
        } finally { CloseHandle(handle); }
    }
    static int[] ids;
    static string client;
    static List<IntPtr> Targets() {
        List<IntPtr> targets=new List<IntPtr>();
        EnumWindows(delegate(IntPtr h,IntPtr arg) {
            int pid;
            GetWindowThreadProcessId(h,out pid);
            if (!ids.Contains(pid) || !IsWindowVisible(h)) return true;
            var name=new System.Text.StringBuilder(128);
            GetClassName(h,name,128);
            if (name.ToString()=="Chrome_WidgetWin_1") targets.Add(h);
            return true;
        }, IntPtr.Zero);
        foreach(int pid in ids) using(var p=Process.GetProcessById(pid)){
            if(p.SessionId!=Process.GetCurrentProcess().SessionId)throw new InvalidOperationException();
            VerifiedStart(pid,client);
        }
        return targets;
    }
    public static string Run(string file, int[] processes, string action, string value) {
        bool restore=false;
        var fg=GetForegroundWindow();
        Thread guard=null;
        try {
            SetProcessDPIAware();
            if(!Idle()) return "game_running";
            var desktop=OpenInputDesktop(0,false,1);
            if(desktop==IntPtr.Zero || fg==IntPtr.Zero)return "locked";
            CloseDesktop(desktop);
            lastInput=InputTime();
            previous=fg;
            done=false;
            guard=new Thread(()=>Guard(Path.GetDirectoryName(file)));
            guard.IsBackground=true;
            guard.Start();
            ids=processes;
            client=file;
            if(action=="open" || action=="start"){
                foreach(int pid in ids) VerifiedStart(pid,file);
                if(!Idle() || InputTime()!=lastInput)return "unsafe_or_changed";
                // A single URI argument to the pinned executable. Never run a registry command.
                var info=new ProcessStartInfo(file,"leigod://open/jump?path="+value) {
                    WorkingDirectory=Path.GetDirectoryName(file), UseShellExecute=true,
                    WindowStyle=ProcessWindowStyle.Hidden };
                using(var process=Process.Start(info)) { Thread.Sleep(ids.Length==0 ? 1800 : 400); }
                return "sent";
            }
            if(action!="exit" && action!="check_paused" &&
               (action!="pause" || String.IsNullOrEmpty(value)))return "unsupported";
            titles=new[]{value};
            var targets=Targets();
            if (targets.Count!=1)return "obstructed";
            win=targets[0];
            GetWindowThreadProcessId(win,out owner);
            restore=IsIconic(win);
            if (restore) {ShowWindowAsync(win,4);Thread.Sleep(900);}
            if(!GetClientRect(win,out bounds))return "window_unavailable";
            return action=="pause" ? Pause() : CheckedExit(action=="exit");
        } catch(Exception) {return "unconfirmed";}
        finally {
            if (restore) {
                int current;
                GetWindowThreadProcessId(win,out current);
                if (current==owner && InputTime()==lastInput) ShowWindowAsync(win,7);
            }
            Thread.Sleep(300);
            done=true;
            if(guard!=null)guard.Join(300);
        }
    }
}
