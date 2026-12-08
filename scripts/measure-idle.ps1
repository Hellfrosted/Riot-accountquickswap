#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [ValidateRange(1, 30)][int]$Runs = 3,
    [ValidateRange(5, 300)][int]$Seconds = 30,
    [switch]$Tray
)

$ErrorActionPreference = 'Stop'
$exe = (Get-Item -LiteralPath $Executable).FullName
$executableHash = (Get-FileHash -LiteralPath $exe).Hash

Add-Type -Namespace RiotAccountQuickswapBenchmark -Name NativeWindow -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("user32.dll", ExactSpelling = true)]
public static extern bool IsWindowVisible(System.IntPtr handle);
'@

function Wait-Window($Process, [IntPtr]$Handle) {
    $deadline = [Diagnostics.Stopwatch]::StartNew()
    do {
        $Process.Refresh()
        if ($Process.HasExited) {
            throw "Process exited with code $($Process.ExitCode) while waiting for the window."
        }
        if ($deadline.Elapsed.TotalSeconds -gt 30) {
            throw 'Timed out waiting for the window.'
        }
        if ($Handle -eq [IntPtr]::Zero) {
            if ($Process.MainWindowHandle -ne [IntPtr]::Zero) { return $Process.MainWindowHandle }
        } elseif (![RiotAccountQuickswapBenchmark.NativeWindow]::IsWindowVisible($Handle)) {
            return
        }
        Start-Sleep -Milliseconds 100
    } while ($true)
}

$samples = for ($run = 1; $run -le $Runs; $run++) {
    $start = [Diagnostics.ProcessStartInfo]::new($exe)
    $start.UseShellExecute = $false
    $sandbox = $null
    $process = $null
    try {
        if ($Tray) {
            # Tray scenario: fresh data dir, no profiles/discovery/update checks (tray disabled in preview).
            $sandbox = [IO.Directory]::CreateTempSubdirectory('riot-accountquickswap-idle-').FullName
            $data = Join-Path $sandbox 'Riot-accountquickswap'
            $null = New-Item -ItemType Directory -Path (Join-Path $data 'data')
            '{"CloseToTray":true,"CheckForUpdates":false}' |
                Set-Content -LiteralPath (Join-Path $data 'data/configs.json')
            foreach ($key in 'APPDATA', 'LOCALAPPDATA', 'PROGRAMDATA') { $start.Environment[$key] = $sandbox }
            $start.Environment['RIOT_ACCOUNTQUICKSWAP_DATA_DIR'] = $data
            $null = $start.Environment.Remove('RIOT_ACCOUNTQUICKSWAP_PREVIEW')
            $null = $start.Environment.Remove('RIOT_SWITCHER_PREVIEW')
        } else {
            $start.Environment['RIOT_ACCOUNTQUICKSWAP_PREVIEW'] = '1'
        }
        $process = [Diagnostics.Process]::Start($start)
        $window = Wait-Window $process ([IntPtr]::Zero)
        Start-Sleep -Seconds 5
        if ($Tray) {
            if (!(Test-Path -LiteralPath (Join-Path $data 'riot-accountquickswap.lock'))) {
                throw 'Process did not open the isolated app data directory.'
            }
            if (!$process.CloseMainWindow()) { throw 'Could not close the window to tray.' }
            Wait-Window $process $window
            Start-Sleep -Seconds 5
        }
        $process.Refresh()
        $startCpu = $process.TotalProcessorTime
        $elapsed = [Diagnostics.Stopwatch]::StartNew()
        $memory = for ($second = 0; $second -lt $Seconds; $second++) {
            Start-Sleep -Seconds 1
            $process.Refresh()
            if ($process.HasExited -or ([RiotAccountQuickswapBenchmark.NativeWindow]::IsWindowVisible($window) -eq [bool]$Tray)) {
                throw 'Process exited or window visibility changed during sampling.'
            }
            [ordered]@{ privateBytes = $process.PrivateMemorySize64; workingSetBytes = $process.WorkingSet64 }
        }
        [ordered]@{
            run = $run
            wallSeconds = $elapsed.Elapsed.TotalSeconds
            cpuSeconds = ($process.TotalProcessorTime - $startCpu).TotalSeconds
            memory = @($memory)
        }
    } finally {
        if ($process) {
            if (!$process.HasExited) {
                if (!$process.CloseMainWindow() -or !$process.WaitForExit(5000)) {
                    $process.Kill()
                    $process.WaitForExit()
                }
            }
            $process.Dispose()
        }
        if ($sandbox) { Remove-Item -LiteralPath $sandbox -Recurse -Force }
    }
}
[ordered]@{
    executable = $exe
    sha256 = $executableHash
    executableBytes = (Get-Item -LiteralPath $exe).Length
    scenario = if ($Tray) { 'Closed to tray; isolated data with no profiles' } else { 'Visible preview window with two sample profiles; no input' }
    samples = @($samples)
} | ConvertTo-Json -Depth 6
