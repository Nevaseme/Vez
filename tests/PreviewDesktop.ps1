# SPDX-License-Identifier: GPL-3.0-or-later
# Keep one native helper alive for the lifetime of each private test desktop.
class PreviewDesktop : System.IDisposable {
    static [string]$Program
    hidden [Diagnostics.Process]$Worker
    [int]$pid

    PreviewDesktop([string]$exe,[string]$arguments,[string]$directory) {
        $info=[Diagnostics.ProcessStartInfo]::new([PreviewDesktop]::Program)
        $info.UseShellExecute=$false
        $info.CreateNoWindow=$true
        $info.RedirectStandardInput=$true
        $info.RedirectStandardOutput=$true
        $info.StandardInputEncoding=[Text.UTF8Encoding]::new($false)
        $info.StandardOutputEncoding=[Text.UTF8Encoding]::new($false)
        $this.Worker=[Diagnostics.Process]::Start($info)
        try {
            $this.pid=$this.Call(@('start',$exe,$arguments,$directory))
        }catch{
            $this.Dispose()
            throw
        }
    }

    hidden [object] Call([object[]]$Request) {
        $this.Worker.StandardInput.WriteLine((ConvertTo-Json -InputObject $Request -Compress))
        $line=$this.Worker.StandardOutput.ReadLineAsync()
        if(!$line.Wait(80000)){throw "Desktop helper timed out during $($Request[0])"}
        if(!$line.Result){throw "Desktop helper exited during $($Request[0])"}
        $response=ConvertFrom-Json -InputObject $line.Result
        if($response.error){throw $response.error}
        return $response.value
    }

    [bool] WaitForExit([int]$ms){return $this.Call(@('wait',$ms))}
    [void] WaitForCommand(){[void]$this.Call(@('command'))}
    [void] CheckAlive([string]$step){[void]$this.Call(@('alive',$step))}
    [IntPtr] Editor(){return $this.Editor('main.typ')}
    [IntPtr] Editor([string]$title){return [IntPtr]::new([long]$this.Call(@('editor',$title)))}
    [IntPtr] LaunchedWindow([string]$title){return [IntPtr]::new([long]$this.Call(@('launched',$title)))}
    [object[]] Elements([IntPtr]$handle){return $this.Call(@('elements',$handle.ToInt64()))}
    [object] Bounds(){return $this.Call(@('bounds'))}
    [string] Titles(){return $this.Call(@('titles'))}
    [IntPtr[]] EditorWindows(){
        $items=$this.Call(@('windows'))
        return [IntPtr[]]@($items | ForEach-Object {[IntPtr]::new([long]$_)})
    }
    [void] UseEditorWindow([IntPtr]$handle){[void]$this.Call(@('select',$handle.ToInt64()))}
    [IntPtr] Popup(){return [IntPtr]::new([long]$this.Call(@('popup')))}
    [bool] ChooseReport([string]$path){return $this.Call(@('choose',$path))}
    [void] ClickPromptButton([IntPtr]$handle){[void]$this.Call(@('button',$handle.ToInt64()))}
    [void] CloseDialog([IntPtr]$handle){[void]$this.Call(@('close',$handle.ToInt64()))}
    [void] Resize([int]$width,[int]$height){[void]$this.Call(@('resize',$width,$height))}
    [void] Key([int]$code){[void]$this.Call(@('key',$code))}
    [int[]] WindowSize(){return $this.Call(@('size'))}
    [int[]] ClientSize(){return $this.Call(@('client'))}
    [int] ScreenBottom(){return $this.Call(@('bottom'))}
    [void] Scroll([int]$x,[int]$y,[int]$direction){[void]$this.Call(@('scroll',$x,$y,$direction))}
    [void] Click([int]$x,[int]$y){[void]$this.Call(@('click',$x,$y))}

    [void] Dispose(){
        if(!$this.Worker){return}
        try {
            $this.Worker.StandardInput.Close()
            if(!$this.Worker.WaitForExit(10000)){
                $this.Worker.Kill()
                $this.Worker.WaitForExit()
                throw 'Desktop helper did not release the private desktop'
            }
        }finally{
            $this.Worker.Dispose()
            $this.Worker=$null
        }
    }
}

$target=if($env:CARGO_TARGET_DIR){[IO.Path]::GetFullPath($env:CARGO_TARGET_DIR)}else{Join-Path (Split-Path $PSScriptRoot) '.build/desktop-tests'}
cargo build --quiet --locked --manifest-path "$PSScriptRoot/desktop/Cargo.toml" --target-dir $target
if($LASTEXITCODE){throw 'Could not build native test desktop'}
[PreviewDesktop]::Program=Join-Path $target 'debug/vez-test-desktop.exe'
