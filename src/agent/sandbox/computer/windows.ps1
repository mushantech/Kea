[void][DesktopInput]::SetProcessDPIAware()
$screen = [System.Windows.Forms.Screen]::PrimaryScreen
$available = [Environment]::UserInteractive -and $null -ne $screen
$state = @{display=$available;input=$available;screen=$available;backend='Windows'}
if ($screen) {
    $state.width = $screen.Bounds.Width
    $state.height = $screen.Bounds.Height
}
if ($plan.action -eq 'status') {
    $state | ConvertTo-Json -Compress
    exit 0
}
if (!$available) { exit 1 }

function List-Targets {
    foreach ($h in [DesktopInput]::Windows()) {
        $owner = [DesktopInput]::Owner($h)
        $rect = [DesktopInput]::Bounds($h)
        if (!$rect -or $rect[2] -lt 2 -or $rect[3] -lt 2) { continue }
        try { $app = [Diagnostics.Process]::GetProcessById([int]$owner).ProcessName } catch { continue }
        if ($plan.value -and $app.IndexOf($plan.value,[StringComparison]::OrdinalIgnoreCase) -lt 0) { continue }
        $target = @{window=([string]$owner+':'+$h.ToInt64());app=$app;width=$rect[2];height=$rect[3];frontApp=($h -eq [DesktopInput]::GetForegroundWindow())}
        if ($plan.value) { $target.title=[DesktopInput]::Title($h) }
        $target
    }
}
if ($plan.action -eq 'windows') {
    $state.windows = @(List-Targets | Select-Object -First 64)
    if (!$plan.capture -or $state.windows.Count -ne 1 -or $state.windows[0].app -ne $plan.value) {
        if ($plan.capture) { $state.error = 'Capture needs one exact application match. Choose a window token instead.' }
        $state | ConvertTo-Json -Depth 4 -Compress
        exit 0
    }
    $plan | Add-Member -NotePropertyName window -NotePropertyValue $state.windows[0].window
    $plan.action = 'screenshot'
}

function Check-Target([bool]$front) {
    if ($handle -eq [IntPtr]::Zero) { return }
    if ([DesktopInput]::Owner($handle) -ne $owner -or ![DesktopInput]::IsWindowVisible($handle)) {
        throw 'The requested window closed. List windows again.'
    }
    $current = [DesktopInput]::Bounds($handle)
    if (!$current -or ($current -join ':') -ne ($geometry -join ':')) {
        throw 'The requested window moved or changed. Observe it again.'
    }
    if ($front -and [DesktopInput]::GetForegroundWindow() -ne $handle) {
        throw 'Bring the target to the foreground with focus, then observe it.'
    }
}
function Point-For([int]$x, [int]$y) {
    if ($x -lt 0 -or $y -lt 0 -or $x -ge $bounds.Width -or $y -ge $bounds.Height) {
        throw 'Use coordinates inside the observed window.'
    }
    return [Drawing.Point]::new(($bounds.Left+$x),($bounds.Top+$y))
}
function Move-To($point) {
    if ($handle -ne [IntPtr]::Zero -and ![DesktopInput]::Hit($handle,$point.X,$point.Y)) { throw 'Another window overlaps that point.' }
    if (![DesktopInput]::SetCursorPos($point.X,$point.Y)) { throw 'Unable to move the pointer.' }
}

function Read-Controls([string]$element) {
    Check-Target $false
    Add-Type -AssemblyName UIAutomationClient
    Add-Type -AssemblyName UIAutomationTypes
    $root = [Windows.Automation.AutomationElement]::FromHandle($handle)
    if (!$root) { throw 'Cannot inspect the window. Use a screenshot instead.' }
    $walker = [Windows.Automation.TreeWalker]::ControlViewWalker
    $queue = [Collections.Generic.Queue[object]]::new()
    $queue.Enqueue($root)
    $count = 0
    while ($queue.Count -gt 0 -and $count -lt 320) {
        $node = $queue.Dequeue()
        $count++
        try {
            $current = $node.Current
            if ($current.IsPassword -or $current.IsOffscreen) { continue }
            $name = $current.Name
            $role = $current.ControlType.ProgrammaticName.Split('.')[-1]
            $box = $current.BoundingRectangle
            if ($role -notin @('Window','Pane','Group','Document') -and !$box.IsEmpty -and $box.Width -gt 0) {
                $token = 'u'+($node.GetRuntimeId() -join '_')
                if ($element) {
                    if ($token -ceq $element) { return $node }
                } else {
                    $x = [int]($box.Left + $box.Width/2 - $bounds.Left)
                    $y = [int]($box.Top + $box.Height/2 - $bounds.Top)
                    if ($x -ge 0 -and $x -lt $bounds.Width -and $y -ge 0 -and $y -lt $bounds.Height) {
                        if (!$name) { $name='' }
                        @{element=$token;label=$name.Substring(0,[Math]::Min(140,$name.Length));role=$role;x=$x;y=$y;disabled=(!$current.IsEnabled);focused=$current.HasKeyboardFocus}
                    }
                }
            }
            $child = $walker.GetFirstChild($node)
            while ($child -and $queue.Count -lt 480) {
                $queue.Enqueue($child)
                $child = $walker.GetNextSibling($child)
            }
        } catch { continue }
    }
}
function Invoke-Control($step) {
    $node = Read-Controls $step.element
    if (!$node -or $node.Current.IsPassword -or !$node.Current.IsEnabled) {
        throw 'Control changed or cannot be edited. Observe the window again.'
    }
    Check-Target $false
    $pattern = $null
    if ($step.action -eq 'press') {
        if ($node.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern,[ref]$pattern)) { $pattern.Invoke(); return }
        if ($node.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern,[ref]$pattern)) { $pattern.Toggle(); return }
        if ($node.TryGetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern,[ref]$pattern)) { $pattern.Select(); return }
    } elseif ($node.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern,[ref]$pattern)) {
        if (!$pattern.Current.IsReadOnly) { $pattern.SetValue([string]$step.value); return }
    }
    throw 'This control does not support that action. Observe before using coordinates.'
}

function Save-Frame {
    Check-Target $false
    if ($bounds.Width -le 0 -or $bounds.Height -le 0 -or ([long]$bounds.Width * $bounds.Height) -gt 32000000) {
        throw 'Reduce the size of the window before taking a screenshot.'
    }
    $image = [Drawing.Bitmap]::new($bounds.Width,$bounds.Height)
    $surface = [Drawing.Graphics]::FromImage($image)
    try {
        if ($handle -ne [IntPtr]::Zero) {
            $dc = $surface.GetHdc()
            try { $captured = [DesktopInput]::PrintWindow($handle,$dc,2) }
            finally { $surface.ReleaseHdc($dc) }
            if (!$captured) { throw 'This window does not support capture. Try observe.' }
            Check-Target $false
        } else {
            $surface.CopyFromScreen($bounds.Location,[Drawing.Point]::Empty,$bounds.Size)
        }
        $image.Save([IO.Path]::Combine([Environment]::CurrentDirectory,'display.jpg'),[Drawing.Imaging.ImageFormat]::Jpeg)
    } finally { $surface.Dispose(); $image.Dispose() }
}

function Invoke-Step($step) {
    if ($step.action -eq 'wait') { Start-Sleep -Milliseconds ([int]$step.ms); return }
    if ($step.action -in @('press','fill')) { Invoke-Control $step; return }
    if ($step.action -eq 'focus') {
        Check-Target $false
        [void][DesktopInput]::SetForegroundWindow($handle)
        Start-Sleep -Milliseconds 65
        Check-Target $true
        return
    }
    Check-Target $true
    if ($null -ne $step.x) {
        $point = Point-For $step.x $step.y
        Move-To $point
    }
    switch ($step.action) {
        'scroll' {
            if ($handle -ne [IntPtr]::Zero -and $null -eq $step.x) {
                $pos = [System.Windows.Forms.Cursor]::Position
                if (![DesktopInput]::Hit($handle,$pos.X,$pos.Y)) { throw 'Supply a point inside the target for scrolling.' }
            }
            [DesktopInput]::MouseEvent(2048,120 * $step.lines)
        }
        'type' { [DesktopInput]::Text([string]$step.value) }
        'key' {
            $aliases = @{cmd='LWin';win='LWin';meta='LWin';ctrl='ControlKey';control='ControlKey';alt='Menu';option='Menu';shift='ShiftKey';return='Enter';esc='Escape';backspace='Back';space='Space'}
            $keys = [string]$step.value -split '\+'
            $codes = foreach ($key in $keys) {
                $name = if ($aliases.ContainsKey($key)) { $aliases[$key] } elseif ($key -match '^[0-9]$') { 'D' + $key } else { $key }
                $code = [int][Enum]::Parse([System.Windows.Forms.Keys],$name,$true)
                if ($code -le 0 -or $code -gt 255) { throw 'Unknown key.' }
                $code
            }
            [DesktopInput]::Chord([ushort[]]$codes)
        }
        'drag' {
            $end = Point-For $step.endX $step.endY
            if ($handle -ne [IntPtr]::Zero -and ![DesktopInput]::Hit($handle,$end.X,$end.Y)) { throw 'Another window overlaps the destination.' }
            [DesktopInput]::MouseEvent(2,0)
            try {
                for ($n=1;$n -le 12;$n++) {
                    Check-Target $true
                    $to = [Drawing.Point]::new([int]($point.X+($end.X-$point.X)*$n/12),[int]($point.Y+($end.Y-$point.Y)*$n/12))
                    Move-To $to
                    Start-Sleep -Milliseconds 8
                }
            } finally { [DesktopInput]::MouseEvent(4,0) }
        }
        'move' { return }
        'right_click' { [DesktopInput]::MouseEvent(8,0); [DesktopInput]::MouseEvent(16,0) }
        default {
            if ($step.action -notin @('click','double_click')) { throw 'Unsupported command.' }
            $count = if ($step.action -eq 'double_click') { 2 } else { 1 }
            for ($i=0;$i -lt $count;$i++) {
                [DesktopInput]::MouseEvent(2,0)
                [DesktopInput]::MouseEvent(4,0)
            }
        }
    }
}

$result = @{action=$plan.action;completed=0}
try {
    $handle = [IntPtr]::Zero
    $bounds = $screen.Bounds
    if ($plan.window) {
        $parts = $plan.window.Split(':')
        $owner = [uint32]$parts[0]
        $handle = [IntPtr]::new([long]$parts[1])
        $geometry = [DesktopInput]::Bounds($handle)
        Check-Target $false
        $bounds = [Drawing.Rectangle]::new($geometry[0],$geometry[1],$geometry[2],$geometry[3])
        $result.window = $plan.window
    }
    $result.width = $bounds.Width
    $result.height = $bounds.Height
    if ($plan.action -eq 'open') {
        $url = [Uri]::new([string]$plan.value,[UriKind]::Absolute)
        if ($url.Scheme -notin @('https','http') -or $url.UserInfo) { exit 1 }
        $start = [Diagnostics.ProcessStartInfo]::new()
        $start.FileName = $url.AbsoluteUri
        $start.UseShellExecute = $true
        [void][Diagnostics.Process]::Start($start)
        $result.dispatched = $true
    } elseif ($plan.action -notin @('screenshot','observe')) {
        $steps = if ($plan.action -eq 'batch') { $plan.steps } else { $plan }
        foreach ($step in $steps) {
            if ($null -ne $step.x) { [void](Point-For $step.x $step.y) }
            if ($step.action -eq 'drag') { [void](Point-For $step.endX $step.endY) }
        }
        foreach ($step in $steps) {
            if ($result.completed -gt 0) { Start-Sleep -Milliseconds 15 }
            Invoke-Step $step
            $result.completed++
        }
        $result.dispatched = $true
        if ($plan.capture -or $plan.window) { Start-Sleep -Milliseconds 45 }
    }
    if ($plan.window -and ($plan.action -eq 'observe' -or (!$plan.capture -and $result.completed -gt 0))) {
        $result.controls = @(Read-Controls '' | Select-Object -First 80)
    }
    if ($plan.capture -or $plan.action -eq 'screenshot') { Save-Frame }
} catch {
    $result.error = if ($_.Exception -is [System.Management.Automation.RuntimeException] -and $_.Exception.Message -match '^[A-Za-z .]+$') {
        $_.Exception.Message
    } else { 'Operation unconfirmed. Observe the target before continuing.' }
}
$result | ConvertTo-Json -Depth 5 -Compress
