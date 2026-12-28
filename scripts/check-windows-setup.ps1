# Install RoomKit Code with its Windows installer, open its window from the
# launcher, install again over the open window, then remove it. For a CI runner:
# it installs for the current user, in the folder of a real installation.
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = 'Stop'
$folder = "$env:LOCALAPPDATA\Programs\roomkit-code"
$command = "$folder\roomkit-code.exe"
$launcher = "$folder\RoomKit Code.exe"
$shortcut = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\RoomKit Code.lnk"
$silent = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'

function Assert([bool]$condition, [string]$message) {
    if (-not $condition) { throw "failed: $message" }
    Write-Output "ok: $message"
}

function Invoke-Program([string]$path, [string[]]$options) {
    $given = if ($options) { @{ ArgumentList = $options } } else { @{} }
    $process = Start-Process $path @given -PassThru
    $null = $process.Handle  # else PowerShell forgets the exit code
    if (-not $process.WaitForExit(300000)) { throw "$path did not finish" }
    return $process.ExitCode
}

# The launcher ends at once: the window belongs to the program it started.
function Wait-Window([string]$title) {
    for ($i = 0; $i -lt 60; $i++) {
        $shown = Get-Process roomkit-code -ErrorAction SilentlyContinue |
            Where-Object { $_.MainWindowHandle -ne 0 -and $_.MainWindowTitle -eq $title }
        if ($shown) { return $shown | Select-Object -First 1 }
        Start-Sleep 1
    }
    throw "no window named $title"
}

function Get-UserPath {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment')
    try { return [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames') } finally { $key.Close() }
}

Assert (-not (Test-Path $folder)) 'nothing installed before'
$path = Get-UserPath

New-Item -ItemType Directory $folder | Out-Null
Set-Content $command 'another program'
Assert ((Invoke-Program $Setup $silent) -ne 0) 'refuses to replace a program it did not install'
Assert ((Get-Content $command) -eq 'another program') 'leaves that program as it was'
Assert (-not (Test-Path $shortcut)) 'leaves no shortcut after a refusal'
Remove-Item -Recurse $folder

Assert ((Invoke-Program $Setup $silent) -eq 0) 'installs'
Assert (Test-Path $shortcut) 'is in the Start menu'
Assert ((Get-UserPath) -split ';' -contains $folder) 'is in the PATH'
Assert ((& $command --version) -match '^roomkit-code \d+\.\d+\.\d+$') 'runs in a terminal'
# Only a managed installation gets as far as looking for a previous version.
$rollback = & cmd /c "`"$command`" --rollback --yes 2>&1"
Assert ("$rollback" -match 'No verified previous version') 'can be updated by the program'

Assert ((Invoke-Program $launcher) -eq 0) 'the launcher starts it'
$window = Wait-Window 'RoomKit Code'
Start-Sleep 5
Assert (-not $window.HasExited) 'opens its window and stays open'

$uninstaller = "$folder\unins000.exe"
Assert ((Invoke-Program $uninstaller $silent) -ne 0) 'is not removed while it runs'
Assert (-not $window.HasExited -and (Test-Path $command)) 'still runs after that'
Assert ((Invoke-Program $Setup $silent) -eq 0) 'installs again over the open window'
Assert (-not $window.HasExited) 'leaves the open window alone'
Assert (@((Get-UserPath) -split ';' -eq $folder).Count -eq 1) 'is in the PATH once'

$window.Kill()
$window.WaitForExit()
# Windows keeps a program's file busy for a moment after its process ends.
Start-Sleep 5
Assert ((Invoke-Program $uninstaller $silent) -eq 0) 'is removed'
# The uninstaller deletes itself from a copy, a moment after it ends.
for ($i = 0; $i -lt 20 -and (Test-Path $folder); $i++) { Start-Sleep 1 }
Assert (-not (Test-Path $folder) -and -not (Test-Path $shortcut)) 'leaves no file and no shortcut'
Assert ((Get-UserPath) -eq $path.TrimEnd(';')) 'leaves the PATH as it was'

# A failure threw before. Without this, the step ends with the code of the last
# command run in a shell: the refused rollback above.
exit 0
