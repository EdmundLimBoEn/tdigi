$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot/../..").Path
$installer = @(Get-ChildItem "$repo/target/release/bundle/nsis/*-setup.exe")
if ($installer.Count -ne 1) { throw 'Expected exactly one NSIS installer' }

$install = Join-Path $env:RUNNER_TEMP 'TDIGI test install'
$fixture = Join-Path $env:RUNNER_TEMP 'TDIGI replay fixture'
$direct = Join-Path $env:RUNNER_TEMP 'TDIGI direct decoder fixture'
$report = Join-Path $fixture 'observed.json'
$directReport = Join-Path $env:RUNNER_TEMP 'windows-decoder-acceptance.json'
$generated = Join-Path $repo 'packaging/generated/windows'
$decoder = Join-Path $install 'decoders/ws/jt9.exe'
if (Get-Command jt9.exe -ErrorAction SilentlyContinue) { throw 'External decoder on PATH before installation' }
if (Get-Command ft8sim.exe -ErrorAction SilentlyContinue) { throw 'External simulator on PATH before installation' }

python "$PSScriptRoot/check-decoder.py" --check-external-only
if ($LASTEXITCODE -ne 0) { throw 'External decoder preflight failed' }
$process = Start-Process -FilePath $installer[0].FullName -ArgumentList "/S /D=$install" -Wait -PassThru
if ($process.ExitCode -ne 0) { throw "NSIS exit $($process.ExitCode)" }
$exe = (Get-Item -LiteralPath (Join-Path $install 'tdigi-desktop.exe')).FullName
python "$PSScriptRoot/check-soapy.py" $install
if ($LASTEXITCODE -ne 0) { throw 'Installed SoapySDR diagnostics failed' }
# The installed manifest must be the independently generated stage manifest.
$manifestHash = (Get-FileHash "$generated/source-index.json" -Algorithm SHA256).Hash
if ((Get-FileHash "$install/source-index.json" -Algorithm SHA256).Hash -ne $manifestHash) {
    throw 'Installed decoder source index differs from staging'
}
if ((Get-FileHash "$install/THIRD-PARTY-NOTICES.md" -Algorithm SHA256).Hash -ne (Get-FileHash "$generated/THIRD-PARTY-NOTICES.md" -Algorithm SHA256).Hash) {
    throw 'Installed third-party notice differs from staging'
}
if (-not (Select-String -Path "$install/THIRD-PARTY-NOTICES.md" -SimpleMatch 'Copyright (C) 2001-2026')) {
    throw 'Missing pinned upstream WS attribution'
}
Get-ChildItem "$generated/licenses" -Recurse -File | ForEach-Object {
    $relative = [IO.Path]::GetRelativePath($generated, $_.FullName)
    $installed = Join-Path $install $relative
    if ((Get-FileHash $installed -Algorithm SHA256).Hash -ne (Get-FileHash $_.FullName -Algorithm SHA256).Hash) {
        throw "Installed component notice differs: $relative"
    }
}
python "$PSScriptRoot/check-decoder.py" --install $install --fixture $direct --simulator $env:TDIGI_FT8SIM --reference $env:TDIGI_WS_REFERENCE --report $directReport
if ($LASTEXITCODE -ne 0) { throw 'Installed decoder parity or missing-DLL mutation failed' }

$env:TDIGI_FIXTURE_DIR = Join-Path $fixture 'demo-iq'
New-Item -ItemType Directory -Path (Join-Path $fixture 'examples') | Out-Null
Copy-Item "$repo/examples/m1-file.yaml" "$fixture/examples/m1-file.yaml"

# Generate the M1 fixture with the pinned upstream simulator; test the rebuilt decoder.
cargo +1.100.1 test --locked -p tdigi-cli --release --test replay replay_expected_messages -- --exact
if ($LASTEXITCODE -ne 0) { throw 'Rebuilt jt9 failed the replay fixture' }

Remove-Item Env:TDIGI_JT9, Env:TDIGI_FT8SIM, Env:TDIGI_FIXTURE_DIR, Env:TDIGI_WS_REFERENCE
$buildPath = $env:Path
$env:Path = "$env:SystemRoot\System32;$env:SystemRoot"
if (Get-Command jt9.exe -ErrorAction SilentlyContinue) { throw 'Decoder on OS-only PATH' }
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
    # The desktop clears effective settings when replay fails.
    if ($observed.phase -ne 'finished') {
        $reason = $observed.state.lastError.message ?? $observed.error
        if ($reason) { throw "Installed replay $($observed.phase). $reason" }
        throw "Unexpected final state $($observed.phase)"
    }
    $observedPath = $observed.state.effective.decoderPath
    if (-not $observedPath) { throw 'Missing effective decoder path' }
    $observedPath = $observedPath -replace '^\\\\\?\\', ''
    $expectedPath = (Get-Item -LiteralPath $decoder).FullName
    if (-not [String]::Equals([IO.Path]::GetFullPath($observedPath), [IO.Path]::GetFullPath($expectedPath), [StringComparison]::OrdinalIgnoreCase)) {
        throw "Expected bundled decoder $expectedPath but application selected $observedPath"
    }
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
    $env:Path = $buildPath
}

$out = Join-Path $repo 'dist/windows'
New-Item -ItemType Directory -Path $out -Force | Out-Null
Copy-Item $installer[0].FullName $out
Copy-Item "$repo/packaging/generated/RUST-NOTICES.html" $out
Copy-Item $report $out
Copy-Item $directReport $out
Copy-Item "$generated/THIRD-PARTY-NOTICES.md" $out
Copy-Item "$generated/source-index.json" $out
Copy-Item "$generated/licenses" $out -Recurse
& (Join-Path $env:ProgramFiles "Git/bin/bash.exe") packaging/source-pack.sh packaging/generated/windows/source/tdigi-source.tar.gz
if ($LASTEXITCODE -ne 0) { throw 'Corresponding source pack failed' }
Copy-Item "$generated/source" $out -Recurse
@(
    "Source revision: $(git rev-parse HEAD)"
    "Rust: $(rustc --version)"
    "Tauri CLI: $(cargo tauri --version)"
    "Runner OS: $env:RUNNER_OS"
    "Runner image: $env:ImageOS $env:ImageVersion"
) | Set-Content "$out/build-manifest.txt"
Get-ChildItem $out -File -Recurse | Sort-Object FullName | ForEach-Object {
    $relative = [IO.Path]::GetRelativePath($out, $_.FullName).Replace([char]92, [char]47)
    "$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant())  $relative"
} | Set-Content "$out/SHA256SUMS" -Encoding ascii
