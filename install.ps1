# Install a published, signed release of the terminal interface for the current
# user: no Rust, no administrator rights, and the PATH only with -AddToPath.
[CmdletBinding()]
param(
    [string]$Version,
    [switch]$AllowUnsigned,
    [switch]$AddToPath
)

function Install-RoomKitCode {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    $repo = 'roomkit-live/roomkit-code'
    # The public half of the key that signs each release's checksum file: the
    # line of src/updates/release-key.pub, which the updater embeds.
    $releaseKey = 'RWSxO7fsDP+u4csK1pHZ2lwcpWCmOmBhgT0Wu5OlCxx6aEwsEe1FDtlK'

    # A 32-bit PowerShell names the system's own architecture in the second one.
    $architecture = $env:PROCESSOR_ARCHITECTURE
    if ($env:PROCESSOR_ARCHITEW6432) { $architecture = $env:PROCESSOR_ARCHITEW6432 }
    if ($architecture -ne 'AMD64') { throw 'Unsupported CPU architecture: the Windows release is for x86-64' }

    # Programs only: Windows PowerShell has a curl alias of its own.
    $curl = Get-Command curl -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $curl) { throw 'curl was not found. Windows 10 version 1803 and later include it' }
    $minisign = Get-Command minisign -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $minisign -and -not $AllowUnsigned) {
        throw 'Install minisign to verify the release (winget install --id jedisct1.minisign, then open a new terminal), or explicitly pass -AllowUnsigned for checksum-only installation'
    }

    if (-not $Version) {
        $latest = & $curl --proto '=https' -fsS --connect-timeout 5 --max-time 15 -o NUL -w '%{redirect_url}' "https://github.com/$repo/releases/latest"
        $prefix = "https://github.com/$repo/releases/tag/"
        if ($LASTEXITCODE -ne 0 -or -not "$latest".StartsWith($prefix, 'Ordinal')) { throw 'Cannot determine the latest stable release' }
        $Version = "$latest".Substring($prefix.Length)
    }
    $number = $Version -creplace '\Av', ''
    if ($number -cnotmatch '\A(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\z') { throw 'Expected a stable version such as v1.2.3' }

    $asset = "roomkit-code-v$number-x86_64-pc-windows-msvc.exe"
    $work = Join-Path ([IO.Path]::GetTempPath()) "roomkit-code-$([Guid]::NewGuid())"
    New-Item -ItemType Directory -Path $work | Out-Null
    try {
        $binary = Join-Path $work $asset
        $names = @("$asset.sha256", $asset)
        if ($minisign) { $names = @("$asset.sha256.minisig") + $names }
        foreach ($name in $names) {
            & $curl --proto '=https' --proto-redir '=https' -fsSL --connect-timeout 5 --speed-limit 1024 --speed-time 30 --max-filesize 268435456 "https://github.com/$repo/releases/download/v$number/$name" -o (Join-Path $work $name)
            if ($LASTEXITCODE -ne 0) { throw "Release download failed: $name" }
        }
        if ($minisign) {
            & $minisign -V -H -q -P $releaseKey -m "$binary.sha256" -x "$binary.sha256.minisig"
            if ($LASTEXITCODE -ne 0) { throw 'Release signature verification failed; nothing installed' }
        } else {
            Write-Warning 'minisign is not installed: the release signature was not checked, only the checksum published beside the binary.'
        }
        $line = [IO.File]::ReadAllText("$binary.sha256")
        if ($line -cnotmatch '\A([0-9a-f]{64})  (\S+)\n\z' -or $Matches[2] -cne $asset) { throw 'Invalid checksum file' }
        if ((Get-FileHash -Algorithm SHA256 -LiteralPath $binary).Hash -ne $Matches[1]) { throw 'Checksum verification failed; nothing installed' }
        if ((& $binary --version) -cne "roomkit-code $number") { throw 'Release binary version mismatch' }

        $destination = $env:ROOMKIT_CODE_BIN_DIR
        if (-not $destination) { $destination = Join-Path $env:LOCALAPPDATA 'Programs\roomkit-code' }
        & $binary --install-dir $destination
        if ($LASTEXITCODE -ne 0) { throw 'Installation failed' }
    } finally {
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }

    if ($AddToPath) { Add-UserPath $destination }
    if (($env:Path -split ';').TrimEnd('\') -notcontains $destination.TrimEnd('\')) {
        if ($AddToPath) { Write-Host 'Open a new terminal to use the new PATH.' }
        else { Write-Host "Add $destination to your PATH, or run this installer again with -AddToPath." }
    }
    Write-Host 'Run roomkit-code in your project. Updates: /update or roomkit-code --self-update.'
}

# Without .NET's own way: it would write the variables the PATH names expanded.
function Add-UserPath([string]$Directory) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    try {
        $path = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
        $entries = @($path -split ';' | Where-Object { $_ })
        $expanded = $entries | ForEach-Object { [Environment]::ExpandEnvironmentVariables($_).TrimEnd('\') }
        if ($expanded -contains $Directory.TrimEnd('\')) { return }
        $key.SetValue('Path', (($entries + $Directory) -join ';'), 'ExpandString')
    } finally {
        $key.Close()
    }
    # .NET tells the open programs of a variable it changes, this one included.
    $signal = "ROOMKIT_CODE_$([Guid]::NewGuid().ToString('N'))"
    [Environment]::SetEnvironmentVariable($signal, '1', 'User')
    [Environment]::SetEnvironmentVariable($signal, [NullString]::Value, 'User')
}

try {
    Install-RoomKitCode
} catch {
    # Leaving with a status would close the window of whoever pasted this.
    if (-not $PSCommandPath) { throw }
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
