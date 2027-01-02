using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public static class DesktopInput {
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr win, out uint pid);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr win);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr win);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr win, out Rect rect);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr win);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr win, uint type);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr win,IntPtr dc,uint flags);
    [DllImport("user32.dll")] static extern bool EnumWindows(Visitor visitor,IntPtr data);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr win, StringBuilder text,int size);
    delegate bool Visitor(IntPtr win, IntPtr data);
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int left,top,right,bottom; }
    [StructLayout(LayoutKind.Sequential)] struct Point { public int x,y; }
    public static uint Owner(IntPtr win) {
        uint pid;
        return GetWindowThreadProcessId(win,out pid) == 0 ? 0 : pid;
    }
    public static string Title(IntPtr win) {
        var text=new StringBuilder(165);
        GetWindowText(win,text,text.Capacity);
        return text.ToString();
    }
    public static bool Hit(IntPtr win,int x,int y) {
        var point = new Point { x=x,y=y };
        return GetAncestor(WindowFromPoint(point),2) == win;
    }
    public static IntPtr[] Windows() {
        var list=new List<IntPtr>();
        EnumWindows(delegate(IntPtr win,IntPtr data) {
            if (IsWindowVisible(win) && !IsIconic(win)) list.Add(win);
            return true;
        },IntPtr.Zero);
        return list.ToArray();
    }
    public static int[] Bounds(IntPtr win) {
        Rect rect;
        if (!GetWindowRect(win,out rect) || !IsWindowVisible(win) || IsIconic(win)) return null;
        return new int[]{rect.left,rect.top,rect.right-rect.left,rect.bottom-rect.top};
    }
    [DllImport("user32.dll")] static extern uint SendInput(uint count, INPUT[] events, int size);
    [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public Data data; }
    [StructLayout(LayoutKind.Explicit)] struct Data {
        [FieldOffset(0)] public Mouse mouse;
        [FieldOffset(0)] public Key key;
    }
    [StructLayout(LayoutKind.Sequential)] struct Mouse {
        public int x, y, data;
        public uint flags, time;
        public UIntPtr extra;
    }
    [StructLayout(LayoutKind.Sequential)] struct Key {
        public ushort code, scan;
        public uint flags, time;
        public UIntPtr extra;
    }
    static void Send(INPUT[] inputs) {
        if (SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(INPUT))) != inputs.Length)
            throw new InvalidOperationException("Input was not accepted by the active window.");
    }
    public static void MouseEvent(uint flags, int value) {
        var item = new INPUT();
        item.data.mouse.flags = flags;
        item.data.mouse.data = value;
        Send(new INPUT[]{item});
    }
    static INPUT Press(ushort code, ushort scan, uint flags) {
        var item = new INPUT();
        item.type = 1;
        item.data.key.code = code;
        item.data.key.scan = scan;
        item.data.key.flags = flags;
        return item;
    }
    public static void Chord(ushort[] codes) {
        var inputs = new INPUT[codes.Length * 2];
        for (int i=0; i<codes.Length; i++) {
            inputs[i] = Press(codes[i],0,0);
            inputs[inputs.Length-i-1] = Press(codes[i],0,2);
        }
        Send(inputs);
    }
    public static void Text(string value) {
        var sequence = new INPUT[value.Length*2];
        for(int i=0;i<value.Length;i++) {
            sequence[2*i]=Press(0,value[i],4);
            sequence[2*i+1]=Press(0,value[i],6);
        }
        Send(sequence);
    }
}
