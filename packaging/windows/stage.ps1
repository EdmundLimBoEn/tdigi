# Test-only decoder extraction; nothing in this scratch tree enters the installer.
$ErrorActionPreference = 'Stop'
$manifest = Get-Content "$PSScriptRoot/decoder-manifest.json" -Raw | ConvertFrom-Json
$scratch = Join-Path $env:RUNNER_TEMP 'tdigi-wsjtx-3.0.2'
New-Item -ItemType Directory -Path $scratch | Out-Null
$installer = Join-Path $scratch 'wsjtx-3.0.2-win64.exe'
$extracted = Join-Path $scratch 'extracted'
curl.exe -fL --retry 3 -o $installer $manifest.installerUrl
if ($LASTEXITCODE -ne 0) { throw 'WSJT-X download failed' }
if ((Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash -ne $manifest.installerSha256) { throw 'WSJT-X SHA-256 mismatch' }
& (Join-Path $env:ProgramFiles '7-Zip/7z.exe') x -tNsis -y "-o$extracted" $installer
if ($LASTEXITCODE -ne 0) { throw 'NSIS archive extraction failed' }
foreach ($name in @('jt9', 'ft8sim')) {
    $exe = (Get-Item -LiteralPath "$extracted/bin/$name.exe").FullName
    "TDIGI_$($name.ToUpperInvariant())=$exe" >> $env:GITHUB_ENV
}
