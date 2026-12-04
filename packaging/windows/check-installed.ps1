$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot/../..").Path
$installer = @(Get-ChildItem "$repo/target/release/bundle/nsis/*-setup.exe")
if ($installer.Count -ne 1) { throw 'Expected exactly one NSIS installer' }

$install = Join-Path $env:RUNNER_TEMP 'TDIGI test install'
$fixture = Join-Path $env:RUNNER_TEMP 'TDIGI replay fixture'
$report = Join-Path $fixture 'observed.json'
$process = Start-Process -FilePath $installer[0].FullName -ArgumentList "/S /D=$install" -Wait -PassThru
if ($process.ExitCode -ne 0) { throw "NSIS exit $($process.ExitCode)" }

$exe = (Get-Item -LiteralPath (Join-Path $install 'tdigi-desktop.exe')).FullName
foreach ($name in @('RUST-NOTICES.html', 'THIRD-PARTY-NOTICES.md', 'LICENSE')) {
    if (-not (Test-Path (Join-Path $install $name) -PathType Leaf)) { throw "Missing notice $name" }
}
$manifest = Get-Content "$PSScriptRoot/decoder-manifest.json" -Raw | ConvertFrom-Json
$unexpected = @(Get-ChildItem $install -Recurse -File | Where-Object {
    $_.Name -in $manifest.files.name
})
if ($unexpected.Count -ne 0) { throw 'WSJT-X components unexpectedly installed' }

# Use the verified scratch installation as the operator's system decoder.
$env:Path = ($env:Path -split ';' | Where-Object {
    $_ -and $_ -notmatch '(?i)msys|mingw|wsjt|cygwin'
}) -join ';'
$env:Path = "$(Split-Path -Parent $env:TDIGI_JT9);$env:Path"
$env:TDIGI_FIXTURE_DIR = Join-Path $fixture 'demo-iq'
New-Item -ItemType Directory -Path (Join-Path $fixture 'examples') | Out-Null
Copy-Item "$repo/examples/m1-file.yaml" "$fixture/examples/m1-file.yaml"

# Generate the M1 oracle fixture using the external jt9 and its DLLs.
cargo +1.100.1 test --locked -p tdigi-cli --release --test replay replay_expected_messages -- --exact
if ($LASTEXITCODE -ne 0) { throw 'External jt9 failed the replay fixture' }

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
    if ($observed.state.effective.decoderPath -notlike "*tdigi-wsjtx-3.0.2*") { throw 'Expected external decoder discovery' }
    if ($observed.phase -ne 'finished') { throw "Unexpected final state $($observed.phase)" }
    if ($observed.banner -ne 'SWL MODE — RX ONLY, TX DISABLED') { throw 'RX-only banner missing' }
    $expected = @(Import-Csv "$repo/crates/tdigi-cli/tests/data/expected.tsv" -Delimiter "`t" | Where-Object { $_.sideband -eq 'usb' })
    if ($observed.state.decodedRecords -ne 2 -or $observed.state.counters.slotsDecoded -ne 1) { throw "Incorrect final counters" }
    if (-not $observed.spectrum.nonempty -or $observed.spectrum.rows -lt 1) { throw "No rendered spectrum" }
    if ($expected.Count -ne 2 -or $observed.rows.Count -ne $expected.Count) { throw 'Expected exactly two golden records' }
    foreach ($row in $expected) {
        $record = @($observed.rows | Where-Object { $_.cells[7] -ceq $row.message })
        if ($record.Count -ne 1 -or [Math]::Abs([int]$record[0].cells[4] - [int]$row.df_hz) -gt 4) {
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
Copy-Item "$repo/packaging/generated/RUST-NOTICES.html" $out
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
