[CmdletBinding(DefaultParameterSetName='Public')]
param(
    [Parameter(ParameterSetName='Public', Mandatory)][ValidatePattern('^[0-9a-fA-F]{40}$')][string]$Thumbprint,
    [Parameter(ParameterSetName='Public', Mandatory)][ValidatePattern('^https://[a-zA-Z0-9.-]+(/[a-zA-Z0-9/_.-]*)?$')][string]$TimestampUrl,
    [Parameter(ParameterSetName='Trial', Mandatory)][ValidatePattern('^[0-9a-f]{12}$')][string]$TrialId,
    [Parameter(ParameterSetName='Trial')][string]$TestBinary,
    [string]$Compiler
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$target = if ($env:CARGO_TARGET_DIR) { [IO.Path]::GetFullPath($env:CARGO_TARGET_DIR) } else { Join-Path $root 'target' }
$binary = if ($TestBinary) { (Resolve-Path -LiteralPath $TestBinary).Path } else { Join-Path $target 'dist/syntra.exe' }
$info = (Get-Item -LiteralPath $binary).VersionInfo
if ($info.ProductName -cne 'Syntra' -or $info.ProductVersion -notmatch '^(\d+\.\d+\.\d+)\.0$') { throw 'Expected a versioned Syntra executable' }
$version = $Matches[1]
if (!$TestBinary -and !(Select-String -LiteralPath "$root/Cargo.toml" -Pattern ('^version = "' + [regex]::Escape($version) + '"$') -Quiet)) { throw 'Stale executable' }
if (!$Compiler) {
    $Compiler = @("$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe") |
        Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
}
if (!$Compiler) { throw 'Inno Setup 6.3+ is required on the build machine' }
$flags = @('/Q', "/DSyntraVersion=$version", "/DBinary=$binary")
if ($TrialId) {
    $flags += "/DTrial=$TrialId"
    $out = Join-Path $target "installer-tests/$TrialId"
} else {
    $sign = (Get-Command signtool.exe -CommandType Application).Source
    $flags += '/Ssyntra=$q' + $sign + '$q sign /fd SHA256 /sha1 ' + $Thumbprint + ' /tr ' + $TimestampUrl + ' /td SHA256 $f'
    $out = Join-Path $target 'packages'
}
$null = [IO.Directory]::CreateDirectory($out)
$stage = [IO.Directory]::CreateTempSubdirectory('syntra-setup-')
try {
    & $Compiler @flags "/O$($stage.FullName)" "$PSScriptRoot/windows/syntra.iss" | Out-Host
    if ($LASTEXITCODE) { throw 'Installer build failed' }
    $name = "syntra-$version-x86_64-setup.exe"
    $setup = Join-Path $stage.FullName $name
    if ($TrialId) {
        $rsa=[Security.Cryptography.RSA]::Create(3072)
        $req=[Security.Cryptography.X509Certificates.CertificateRequest]::new('CN=Syntra Local Installer Test',$rsa,[Security.Cryptography.HashAlgorithmName]::SHA256,[Security.Cryptography.RSASignaturePadding]::Pkcs1)
        $usage=[Security.Cryptography.OidCollection]::new()
        $null=$usage.Add([Security.Cryptography.Oid]::new('1.3.6.1.5.5.7.3.3'))
        $req.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509EnhancedKeyUsageExtension]::new($usage,$true))
        $req.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509KeyUsageExtension]::new([Security.Cryptography.X509Certificates.X509KeyUsageFlags]::DigitalSignature,$true))
        $cert=$req.CreateSelfSigned([DateTimeOffset]::UtcNow.AddMinutes(-5),[DateTimeOffset]::UtcNow.AddDays(1))
        try {
            $result = Set-AuthenticodeSignature -FilePath $setup -Certificate $cert -HashAlgorithm SHA256 -IncludeChain Signer
            if ($result.SignerCertificate.Thumbprint -ne $cert.Thumbprint -or $result.Status -notin 'UnknownError','NotTrusted') { throw 'Unexpected test signature or trust' }
            [IO.File]::WriteAllBytes((Join-Path $out "test-$version.cer"), $cert.RawData)
        } finally {
            $cert.Dispose()
            $rsa.Dispose()
        }
        $name = "test-$name"
    } else {
        $result = Get-AuthenticodeSignature -LiteralPath $setup
        if ($result.Status -ne 'Valid' -or $result.SignerCertificate.Thumbprint -ne $Thumbprint -or !$result.TimeStamperCertificate) { throw 'Missing trusted, timestamped signature' }
        & $sign verify /pa /all $setup | Out-Host
        if ($LASTEXITCODE) { throw 'Invalid Authenticode signature' }
    }
    $dest = Join-Path $out $name
    Copy-Item -LiteralPath $setup -Destination $dest -Force
    if ((Get-FileHash -LiteralPath $dest).Hash -ne (Get-FileHash -LiteralPath $setup).Hash) { throw 'Installer copy mismatch' }
    $dest
} finally {
    if ($stage.Parent.FullName -eq [IO.Path]::GetTempPath().TrimEnd('\') -and $stage.Name.StartsWith('syntra-setup-')) {
        Remove-Item -LiteralPath $stage.FullName -Recurse -Force
    }
}
