$ErrorActionPreference = 'Stop'
python -m pip install --disable-pip-version-check --require-hashes --only-binary=:all: -r "$PSScriptRoot/requirements.txt"
if ($LASTEXITCODE -ne 0) { throw 'PE inspector installation failed' }
python "$PSScriptRoot/stage-decoder.py"
if ($LASTEXITCODE -ne 0) { throw 'Windows decoder build or staging failed' }
