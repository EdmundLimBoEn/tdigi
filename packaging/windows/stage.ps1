$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot/../..").Path
$manifest = Get-Content "$PSScriptRoot/decoder-manifest.json" -Raw | ConvertFrom-Json
$scratch = Join-Path $env:RUNNER_TEMP 'tdigi-wsjtx-3.0.2'
New-Item -ItemType Directory -Path $scratch | Out-Null

function Download-Verified($url, $path, $sha) {
    curl.exe -fL --retry 3 -o $path $url
    if ($LASTEXITCODE -ne 0) { throw "Download failed: $url" }
    if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $sha) {
        throw "SHA-256 mismatch: $path"
    }
}

$installer = Join-Path $scratch 'wsjtx-3.0.2-win64.exe'
$source = Join-Path $scratch 'wsjtx-3.0.2-src.tar.gz'
$extracted = Join-Path $scratch 'extracted'
Download-Verified $manifest.installerUrl $installer $manifest.installerSha256
Download-Verified $manifest.sourceUrl $source $manifest.sourceSha256

& (Join-Path $env:ProgramFiles '7-Zip/7z.exe') x -tNsis -y "-o$extracted" $installer
if ($LASTEXITCODE -ne 0) { throw 'NSIS archive extraction failed' }

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
$dumpbin = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe' | Select-Object -First 1
if (-not $dumpbin) { throw 'MSVC dumpbin not found' }

$stage = Join-Path $repo 'crates/tdigi-app/decoders/wsjtx'
python "$PSScriptRoot/stage-decoder.py" --installer $installer --source $source --extracted $extracted --stage $stage --dumpbin $dumpbin
if ($LASTEXITCODE -ne 0) { throw 'Decoder staging failed' }

# Only the tests receive these explicit paths; installed-app smoke clears them.
"TDIGI_JT9=$stage/jt9.exe" >> $env:GITHUB_ENV
"TDIGI_FT8SIM=$extracted/bin/ft8sim.exe" >> $env:GITHUB_ENV
"TDIGI_WSJT_SOURCE=$source" >> $env:GITHUB_ENV
