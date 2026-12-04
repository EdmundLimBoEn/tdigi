$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot/../..").Path
$installer = @(Get-ChildItem "$repo/target/release/bundle/nsis/*-setup.exe")
if ($installer.Count -ne 1) { throw 'Expected exactly one NSIS installer' }

$install = Join-Path $env:RUNNER_TEMP 'TDIGI test install'
$fixture = Join-Path $env:RUNNER_TEMP 'TDIGI replay fixture'
$report = Join-Path $fixture 'observed.json'
$process = Start-Process -FilePath $installer[0].FullName -ArgumentList "/S /D=$install" -Wait -PassThru
if ($process.ExitCode -ne 0) { throw "NSIS exit $($process.ExitCode)" }

$decoder = Join-Path $install 'decoders/wsjtx'
$manifest = Get-Content "$PSScriptRoot/decoder-manifest.json" -Raw | ConvertFrom-Json
foreach ($file in $manifest.files) {
    $actual = (Get-FileHash -LiteralPath (Join-Path $decoder $file.name) -Algorithm SHA256).Hash
    if ($actual -ne $file.sha256) { throw "Installed $($file.name) SHA mismatch" }
}
$exe = (Get-Item -LiteralPath (Join-Path $install 'tdigi-desktop.exe')).FullName

# A successful replay must not find any alternative WSJT-X/MSYS2 runtime.
$env:Path = ($env:Path -split ';' | Where-Object {
    $_ -and $_ -notmatch '(?i)msys|mingw|wsjt|cygwin'
}) -join ';'
if (Get-Command jt9.exe -ErrorAction SilentlyContinue) { throw 'Unexpected jt9 on PATH' }
$env:TDIGI_JT9 = Join-Path $decoder 'jt9.exe'
$env:TDIGI_FIXTURE_DIR = Join-Path $fixture 'demo-iq'
New-Item -ItemType Directory -Path (Join-Path $fixture 'examples') | Out-Null
Copy-Item "$repo/examples/m1-file.yaml" "$fixture/examples/m1-file.yaml"

# Generate the M1 oracle fixture and exercise the installed jt9 and its DLLs.
cargo +1.100.1 test --locked -p tdigi-cli --release --test replay replay_expected_messages -- --exact
if ($LASTEXITCODE -ne 0) { throw 'Packaged jt9 failed the replay fixture' }

Remove-Item Env:TDIGI_JT9, Env:TDIGI_FT8SIM, Env:TDIGI_FIXTURE_DIR
$arguments = @('--replay', "`"$fixture/examples/m1-file.yaml`"", '--smoke-report', "`"$report`"")
$app = Start-Process -FilePath $exe -ArgumentList $arguments -WorkingDirectory $fixture -PassThru
try {
    $deadline = [DateTime]::UtcNow.AddSeconds(120)
    $windowSeen = $false
    while (-not $app.HasExited -and [DateTime]::UtcNow -lt $deadline) {
        $app.Refresh()
        if ($app.MainWindowHandle -ne 0) { $windowSeen = $true }
        Start-Sleep -Milliseconds 100
    }
    if (-not $app.HasExited) { throw 'Installed app smoke timed out' }
    if ($app.ExitCode -ne 0) { throw "Installed app exited $($app.ExitCode)" }
    if (-not $windowSeen) { throw 'No native TDIGI window observed' }
    $observed = Get-Content $report -Raw | ConvertFrom-Json
    if ($observed.heartbeats.Count -lt 2) { throw 'Missing real webview heartbeats' }
    for ($i = 1; $i -lt $observed.heartbeats.Count; $i++) {
        if ($observed.heartbeats[$i] -le $observed.heartbeats[$i - 1]) { throw 'Heartbeat sequence did not increase' }
    }
    if ($observed.phase -ne 'finished') { throw "Unexpected final state $($observed.phase)" }
    if ($observed.banner -ne 'SWL MODE — RX ONLY, TX DISABLED') { throw 'RX-only banner missing' }
    $expected = @(Import-Csv "$repo/crates/tdigi-cli/tests/data/expected.tsv" -Delimiter "`t" | Where-Object { $_.sideband -eq 'usb' })
    if ($expected.Count -ne 2 -or $observed.records.Count -ne $expected.Count) { throw 'Expected exactly two golden records' }
    foreach ($row in $expected) {
        $record = @($observed.records | Where-Object { $_.message -ceq $row.message })
        if ($record.Count -ne 1 -or [Math]::Abs($record[0].dfHz - [int]$row.df_hz) -gt 4) {
            throw "Missing or incorrect decode: $($row.message)"
        }
    }
    Get-Content -LiteralPath $report
} finally {
    if (-not $app.HasExited) { $app.Kill(); $app.WaitForExit() }
}

$out = Join-Path $repo 'dist/windows'
New-Item -ItemType Directory -Path $out -Force | Out-Null
Copy-Item $installer[0].FullName $out
Copy-Item "$decoder/decoder-manifest.json", "$decoder/DECODER-NOTICES.md", "$decoder/AUTHORS", "$decoder/COPYING" $out
Copy-Item -LiteralPath $env:TDIGI_WSJT_SOURCE -Destination $out
Copy-Item $report $out
Copy-Item "$repo/packaging/THIRD-PARTY-NOTICES.md" $out
git archive --format=tar.gz --prefix=tdigi-0.1.0/ -o "$out/tdigi-0.1.0.tar.gz" HEAD
if ($LASTEXITCODE -ne 0) { throw 'Source archive failed' }
@(
    "Source revision: $(git rev-parse HEAD)"
    "Rust: $(rustc --version)"
    "Tauri CLI: $(cargo tauri --version)"
    "Runner OS: $env:RUNNER_OS"
    "Runner image: $env:ImageOS $env:ImageVersion"
) | Set-Content "$out/build-manifest.txt"
Get-ChildItem $out -File | Sort-Object Name | ForEach-Object {
    "$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant())  $($_.Name)"
} | Set-Content "$out/SHA256SUMS" -Encoding ascii
