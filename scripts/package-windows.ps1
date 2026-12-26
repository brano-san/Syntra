$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
$version = (Select-String '^version = "([0-9]+\.[0-9]+\.[0-9]+)"$' Cargo.toml).Matches.Groups[1].Value
if (!$version) { throw 'No stable workspace version' }
$env:SYNTRA_REQUIRE_HOSTD = '1'
cargo build --locked --profile dist -p syntra --bin syntra
if ($LASTEXITCODE) { throw 'Build failed' }
$exe = Get-Item -LiteralPath (Join-Path $target 'dist/syntra.exe')
if ($exe.VersionInfo.ProductVersion -ne "$version.0" -or $exe.VersionInfo.ProductName -ne 'Syntra') { throw 'Windows version mismatch' }
$bytes = [IO.File]::ReadAllBytes($exe.FullName)
if ([BitConverter]::ToUInt16($bytes, [BitConverter]::ToInt32($bytes, 60) + 4) -ne 0x8664) { throw 'Expected an x86_64 executable' }
$out = [IO.Directory]::CreateDirectory((Join-Path (Resolve-Path $target).Path 'packages'))
$archive = Join-Path $out.FullName "syntra-$version-x86_64-windows.zip"
Compress-Archive -LiteralPath $exe.FullName, 'LICENSE', 'THIRD-PARTY.md', 'README.md' -DestinationPath $archive -Force
$stage = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
try {
    Expand-Archive -LiteralPath $archive -DestinationPath $stage
    $copy = Join-Path $stage 'syntra.exe'
    if ((Get-FileHash $copy).Hash -ne (Get-FileHash $exe.FullName).Hash) { throw 'Corrupt archive' }
    if ((Get-ChildItem -LiteralPath $stage -Force).Count -ne 4) { throw 'Unexpected content' }
    $app = Start-Process -FilePath $copy -ArgumentList '--version' -WindowStyle Hidden -PassThru
    if (!$app.WaitForExit(10000) -or $app.ExitCode) { throw 'Cannot run packaged binary' }
} finally {
    if ((Test-Path -LiteralPath $stage) -and ([IO.Path]::GetDirectoryName((Resolve-Path $stage).Path) -eq [IO.Path]::GetTempPath().TrimEnd('\'))) {
        Remove-Item -LiteralPath $stage -Recurse -Force
    }
}
Get-FileHash $archive
