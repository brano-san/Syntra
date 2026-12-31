[CmdletBinding()]
param([string]$PreviousBinary, [string]$Compiler, [switch]$Launch)
$ErrorActionPreference = 'Stop'
$id = [guid]::NewGuid().ToString('N').Substring(0,12)
$stage = [IO.Directory]::CreateTempSubdirectory("syntra-$id-")
$app = Join-Path $stage.FullName 'App'
$profilePath = Join-Path $stage.FullName 'Profile'
$registry = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Syntra.Installer.Test.${id}_is1"
$link = Join-Path ([Environment]::GetFolderPath('Programs')) "Syntra Installer Test $id.lnk"
if ((Test-Path -LiteralPath $registry) -or (Test-Path -LiteralPath $link)) { throw 'Test identity is in use' }
$null = [IO.Directory]::CreateDirectory($profilePath)
$marker = Join-Path $profilePath 'keep.txt'
[IO.File]::WriteAllText($marker, $id)
$original = $env:SYNTRA_DATA
$env:SYNTRA_DATA = $profilePath

if ($Launch -and !('SyntraSetup.TestWindow' -as [type])) {
    Add-Type -Namespace SyntraSetup -Name TestWindow -MemberDefinition @"
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr FindWindow(string className, string title);
    [DllImport("user32.dll")]
    static extern uint GetWindowThreadProcessId(IntPtr handle, out uint pid);
    [DllImport("user32.dll")]
    static extern bool PostMessage(IntPtr handle, uint message, IntPtr w, IntPtr l);
    public static bool Check(int process, int thread, bool close) {
        IntPtr handle = FindWindow("Syntra-" + thread, null);
        uint pid;
        if (handle == IntPtr.Zero || GetWindowThreadProcessId(handle, out pid) != thread || pid != process) return false;
        return !close || PostMessage(handle, 22, new IntPtr(1), IntPtr.Zero);
    }
"@
}
function Invoke-SyntraTrial([string]$File, [string]$Options) {
    $run = Start-Process -FilePath $File -ArgumentList $Options -WindowStyle Hidden -PassThru
    if (!$run.WaitForExit(60000)) { throw "Timeout for $File" }
    if ($run.ExitCode) { throw "Exit $($run.ExitCode) from $File" }
}
function Test-SyntraInstall([string]$Setup, [string]$Binary) {
    Invoke-SyntraTrial $Setup "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /DIR=`"$app`""
    $exe = Join-Path $app 'syntra.exe'
    if ((Get-FileHash -LiteralPath $Binary).Hash -ne (Get-FileHash -LiteralPath $exe).Hash) { throw 'Installed binary mismatch' }
    $installed = Get-ItemProperty -LiteralPath $registry
    if ($installed.InstallLocation.TrimEnd('\') -ne $app) { throw 'Wrong install location' }
    if (!(Test-Path -LiteralPath $link) -or (New-Object -ComObject WScript.Shell).CreateShortcut($link).TargetPath -ne $exe) { throw 'Missing shortcut' }
    $folder = (New-Object -ComObject Shell.Application).NameSpace((Split-Path -Parent $link))
    $modelId = $folder.ParseName((Split-Path -Leaf $link)).ExtendedProperty('System.AppUserModel.ID')
    if ($modelId -cne 'io.github.brano-san.syntra') { throw 'Wrong shortcut AppUserModelID' }
    Invoke-SyntraTrial $exe '--version'
    if ($Launch) {
        $database = Join-Path $profilePath 'syntra.db'
        $run = Start-Process -FilePath $exe -WorkingDirectory $app -WindowStyle Hidden -PassThru
        try {
            $windowThread = $null
            for ($n = 0; $n -lt 100 -and !$run.HasExited; $n++) {
                $run.Refresh()
                $windowThread = $run.Threads | Where-Object { [SyntraSetup.TestWindow]::Check($run.Id, $_.Id, $false) } | Select-Object -First 1
                if ($windowThread -and (Test-Path -LiteralPath $database)) { break }
                Start-Sleep -Milliseconds 100
            }
            if ($run.HasExited -or !$windowThread -or !(Test-Path -LiteralPath $database)) { throw 'Installed app did not open its profile' }
            Start-Sleep -Milliseconds 500
            $run.Refresh()
            if (![SyntraSetup.TestWindow]::Check($run.Id, $windowThread.Id, $true)) { throw 'Close request failed' }
            if (!$run.WaitForExit(15000)) { throw 'Shutdown timed out' }
            if ($run.ExitCode) { throw "Unexpected exit $($run.ExitCode)" }
        } finally {
            if (!$run.HasExited) { $run.Kill(); $run.WaitForExit() }
        }
        Write-Host "Opened and closed Syntra with a $((Get-Item -LiteralPath $database).Length) byte database"
    }
    if ([IO.File]::ReadAllText($marker) -ne $id) { throw 'Profile changed' }
    Write-Host "Installed $($installed.DisplayVersion) and checked Start menu"
}
try {
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path (Split-Path $PSScriptRoot) 'target' }
    $binary = Join-Path $target 'dist/syntra.exe'
    $setup = & "$PSScriptRoot/package-setup.ps1" -TrialId $id -Compiler $Compiler
    $older = if ($PreviousBinary) { & "$PSScriptRoot/package-setup.ps1" -TrialId $id -TestBinary $PreviousBinary -Compiler $Compiler } else { $setup }
    Test-SyntraInstall $older $(if ($PreviousBinary) { $PreviousBinary } else { $binary })
    Test-SyntraInstall $setup $binary
    if ($Launch) {
        $databaseFiles = Get-ChildItem -LiteralPath $profilePath -Filter 'syntra.db*' -File | Get-FileHash
        if (!$databaseFiles) { throw 'No database to check' }
    }
    if ($PreviousBinary) {
        $blocked = Start-Process -FilePath $older -ArgumentList "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /DIR=`"$app`"" -WindowStyle Hidden -PassThru
        if (!$blocked.WaitForExit(30000) -or !$blocked.ExitCode -or (Get-FileHash -LiteralPath $binary).Hash -ne (Get-FileHash -LiteralPath "$app/syntra.exe").Hash) { throw 'Downgrade was not blocked' }
    }
} finally {
    $env:SYNTRA_DATA = $original
    $uninstall = Join-Path $app 'unins000.exe'
    if (Test-Path -LiteralPath $uninstall) {
        $entry = Get-ItemProperty -LiteralPath $registry
        if ($entry.InstallLocation.TrimEnd('\') -ne $app -or $entry.UninstallString.Trim('"') -ne $uninstall) { throw 'Unexpected uninstall target' }
        Invoke-SyntraTrial $uninstall '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART'
    }
}
if ((Test-Path -LiteralPath $registry) -or (Test-Path -LiteralPath $link) -or (Test-Path -LiteralPath "$app/syntra.exe") -or [IO.File]::ReadAllText($marker) -ne $id) { throw 'Uninstall validation failed' }
if ($Launch) {
    foreach ($item in $databaseFiles) {
        if ((Get-FileHash -LiteralPath $item.Path).Hash -ne $item.Hash) { throw 'Profile changed during uninstall' }
    }
}
Write-Host 'Uninstalled the test copy and preserved the profile'
if ($stage.Parent.FullName -eq [IO.Path]::GetTempPath().TrimEnd('\') -and $stage.Name.StartsWith("syntra-$id-")) {
    Remove-Item -LiteralPath $stage.FullName -Recurse -Force
}
