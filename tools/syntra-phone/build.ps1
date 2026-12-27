param([string]$Sdk = $env:ANDROID_HOME, [string]$Output = "$PSScriptRoot/../../target/phone")
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if ($PSVersionTable.PSVersion -lt [version]'7.4') { throw 'Use PowerShell 7.4 or newer' }
$tools = Join-Path $Sdk 'build-tools/35.0.0'
$android = Join-Path $Sdk 'platforms/android-35/android.jar'
$root = [IO.Directory]::CreateDirectory($Output).FullName
$work = [IO.Directory]::CreateDirectory((Join-Path $root ([guid]::NewGuid().ToString('N')))).FullName
$jar = Join-Path $root 'zxing-3.5.3.jar'
if (!(Test-Path -LiteralPath $jar)) {
    Invoke-WebRequest -Uri 'https://repo.maven.apache.org/maven2/com/google/zxing/core/3.5.3/core-3.5.3.jar' -OutFile $jar
}
if ((Get-FileHash -LiteralPath $jar -Algorithm SHA256).Hash -ne '8D8064C1636FDAEF7189DD9055C7D59950A8940A12F2293956446EC3C109FD82') { throw 'Unexpected ZXing core archive' }
[IO.Directory]::CreateDirectory("$work/res/drawable-nodpi") | Out-Null
Copy-Item -LiteralPath "$PSScriptRoot/../../assets/icon/hicolor/192x192/apps/syntra.png" -Destination "$work/res/drawable-nodpi/syntra.png"
& "$tools/aapt2.exe" compile --dir "$work/res" -o "$work/icons.zip"
& "$tools/aapt2.exe" link -I $android --manifest "$PSScriptRoot/AndroidManifest.xml" -A "$PSScriptRoot/assets" -o "$work/phone.apk" "$work/icons.zip"
$files = Get-ChildItem -LiteralPath "$PSScriptRoot/src" -Filter '*.java' -File -Recurse
javac -encoding UTF-8 -source 11 -target 11 -Xlint:-options -classpath "$android$([IO.Path]::PathSeparator)$jar" -d "$work/classes" $files.FullName
jar --create --file "$work/client.jar" -C "$work/classes" .
java -cp "$tools/lib/d8.jar" com.android.tools.r8.D8 --min-api 29 --lib $android --output $work "$work/client.jar" $jar
jar --update --file "$work/phone.apk" -C $work classes.dex
& "$tools/zipalign.exe" -p 4 "$work/phone.apk" "$work/aligned.apk"
$key = Join-Path $root 'syntra-test.p12'
if (!(Test-Path -LiteralPath $key)) {
    keytool -genkeypair -storetype PKCS12 -keystore $key -storepass android -alias localtest -keyalg RSA -keysize 3072 -dname "CN=Syntra Local Test" -validity 365
}
$apk = Join-Path $root 'syntra-phone-test.apk'
java -jar "$tools/lib/apksigner.jar" sign --ks $key --ks-pass pass:android --out $apk "$work/aligned.apk"
java -jar "$tools/lib/apksigner.jar" verify --verbose $apk
& "$tools/aapt2.exe" dump badging $apk | Select-String 'package:|launchable-activity:'
Get-FileHash -LiteralPath $apk
