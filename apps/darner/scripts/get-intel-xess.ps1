# Fetches Intel's XeSS: frame generation (libxess_fg.dll), its low latency library (libxell.dll) and the upscaler (libxess.dll), from Intel's own
# GitHub (the XeSS SDK, intel/xess) into a folder: <To>, by default %LOCALAPPDATA%\darner\intel-xess, where
# darner.exe looks for them (`darner get-xess`, and the offer at a start, run this with -To). They are Intel's, under
# Intel's licence (saved beside them: read it); this repository does not carry them, so each person gets them from
# Intel directly. The archive is checked against the SHA-256 of the one Darner was tested with, each file against its own.
param(
    [string]$To = '',
    # For tests only: another address for the archive (a file:// address works) instead of Intel's.
    [string]$From = ''
)
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
$bin = if ($To) { $To } else { Join-Path $env:LOCALAPPDATA 'darner\intel-xess' }
$url = if ($From) { $From } else { 'https://github.com/intel/xess/releases/download/v3.0.2/XeSS_SDK_3.0.2.zip' }
$archive = '88B8A373F30E33F3558A77A93E634F11B8132FC3047EA1A8EDEEAD32B8471990'
$files = [ordered]@{
    'libxess_fg.dll' = 'EC5E0C65E075570C6EDE72618BB666D0BE0C2E10B2EA9762C0FE8CB8E375AB27'
    'libxell.dll'    = 'D2030DCD694FDA8F2EC7E044B13E6DB8F0B56D4BA9113A5EFAD334E3F3DED8C7'
    'libxess.dll'    = '251659DD84A3E84DE67C886A4186E01F3ECA49B00641906FE38BB6B807E5D5B7'
}

Write-Host "Intel XeSS (XeSS SDK 3.0.2), from github.com/intel/xess:"
New-Item -ItemType Directory -Force $bin | Out-Null
$missing = @($files.Keys | Where-Object { $f = Join-Path $bin $_; -not ((Test-Path $f) -and (Get-FileHash $f -Algorithm SHA256).Hash -eq $files[$_]) })
if ($missing.Count -eq 0) {
    Write-Host "  already there: $bin"
    exit 0
}
$zip = Join-Path $bin 'xess-sdk.zip.part'
$done = $false
try {
    if (Get-Command curl.exe -ErrorAction SilentlyContinue) {
        & curl.exe --location --fail --silent --show-error --progress-bar --output $zip $url
        if ($LASTEXITCODE -ne 0) { throw "could not get $url" }
    } else {
        Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing -ErrorAction Stop
    }
    $hash = (Get-FileHash $zip -Algorithm SHA256).Hash
    if ($hash -ne $archive) { throw "the archive is not the one this build was tested with (SHA-256 $hash); not kept" }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $opened = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
        # Only what is named here is taken out of it.
        foreach ($name in @($files.Keys) + 'LICENSE.txt') {
            $inside = if ($name -eq 'LICENSE.txt') { $name } else { "bin/$name" }
            $entry = $opened.Entries | Where-Object { $_.FullName.Replace('\', '/') -eq $inside } | Select-Object -First 1
            if (-not $entry) { throw "$inside is not in the archive" }
            $to = Join-Path $bin $(if ($name -eq 'LICENSE.txt') { 'intel-xess-license.txt' } else { $name })
            $part = "$to.part"
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $part, $true)
            if ($files.Contains($name) -and (Get-FileHash $part -Algorithm SHA256).Hash -ne $files[$name]) {
                Remove-Item $part -Force
                throw "$name is not the file this build was tested with; not kept"
            }
            Move-Item $part $to -Force
            Write-Host ("  {0}  {1:N1} MB" -f (Split-Path $to -Leaf), ((Get-Item $to).Length / 1MB))
        }
    } finally { $opened.Dispose() }
    $done = $true
} finally {
    Remove-Item $zip -ErrorAction SilentlyContinue
}
if (-not $done) { exit 1 }
Write-Host ''
Write-Host "Done: $bin"
