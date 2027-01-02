# Only the trusted helper is executed. Input is a validated Plan on stdin.
$ErrorActionPreference = 'Stop'
[Console]::InputEncoding = [System.Text.UTF8Encoding]::new($false)
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$plan = [Console]::In.ReadToEnd() | ConvertFrom-Json
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class DesktopInput {
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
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
        foreach(char c in value) {
            Send(new INPUT[]{Press(0,c,4),Press(0,c,6)});
        }
    }
}
'@
[void][DesktopInput]::SetProcessDPIAware()
$screen = [System.Windows.Forms.Screen]::PrimaryScreen
if ($plan.action -eq 'status') {
    $available = [Environment]::UserInteractive -and $null -ne $screen
    @{display=$available;input=$available;screen=$available;backend='Windows'} | ConvertTo-Json -Compress
    exit 0
}
if (!$screen -or ![Environment]::UserInteractive) { exit 1 }
$bounds = $screen.Bounds
switch ($plan.action) {
    'open' {
        $url = [Uri]::new([string]$plan.value,[UriKind]::Absolute)
        if ($url.Scheme -notin @('https','http') -or $url.UserInfo) { exit 1 }
        $start = [Diagnostics.ProcessStartInfo]::new()
        $start.FileName = $url.AbsoluteUri
        $start.UseShellExecute = $true
        [void][Diagnostics.Process]::Start($start)
    }
    'screenshot' {
        $image = [Drawing.Bitmap]::new($bounds.Width,$bounds.Height)
        $surface = [Drawing.Graphics]::FromImage($image)
        try {
            $surface.CopyFromScreen($bounds.Location,[Drawing.Point]::Empty,$bounds.Size)
            $image.Save([IO.Path]::Combine([Environment]::CurrentDirectory,'display.jpg'),[Drawing.Imaging.ImageFormat]::Jpeg)
        } finally { $surface.Dispose(); $image.Dispose() }
        @{screen='Windows';width=$bounds.Width;height=$bounds.Height} | ConvertTo-Json -Compress
        exit 0
    }
    'scroll' { [DesktopInput]::MouseEvent(2048,120 * $plan.lines) }
    'type' { [DesktopInput]::Text([string]$plan.value) }
    'key' {
        $aliases = @{cmd='LWin';win='LWin';ctrl='ControlKey';alt='Menu';shift='ShiftKey';return='Enter';esc='Escape';backspace='Back';space='Space'}
        $keys = [string]$plan.value -split '\+'
        if ($keys.Count -gt 8) { exit 1 }
        $codes = foreach ($key in $keys) {
            $name = if ($aliases.ContainsKey($key)) { $aliases[$key] } elseif ($key -match '^[0-9]$') { 'D' + $key } else { $key }
            if ($name -notmatch '^[a-z][a-z0-9]+$|^[a-z]$') { exit 1 }
            $code = [int][Enum]::Parse([System.Windows.Forms.Keys],$name,$true)
            if ($code -le 0 -or $code -gt 255) { exit 1 }
            $code
        }
        [DesktopInput]::Chord([ushort[]]$codes)
    }
    default {
        if ($plan.action -notin @('move','click','right_click','double_click')) { exit 1 }
        if (!$bounds.Contains([int]$plan.x,[int]$plan.y)) { exit 1 }
        if (![DesktopInput]::SetCursorPos($plan.x,$plan.y)) { exit 1 }
        if ($plan.action -eq 'right_click') {
            [DesktopInput]::MouseEvent(8,0)
            [DesktopInput]::MouseEvent(16,0)
        } elseif ($plan.action -ne 'move') {
            $count = if ($plan.action -eq 'double_click') { 2 } else { 1 }
            for ($i=0; $i -lt $count; $i++) {
                [DesktopInput]::MouseEvent(2,0)
                [DesktopInput]::MouseEvent(4,0)
            }
        }
    }
}
@{action=$plan.action;dispatched=$true} | ConvertTo-Json -Compress
