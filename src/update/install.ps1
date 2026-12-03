$ErrorActionPreference = 'Stop'
$target = $env:DESKTOPNOTCH_UPDATE_TARGET
$directory = $env:DESKTOPNOTCH_UPDATE_DIR
$download = Join-Path $directory 'DesktopNotch.exe'
$backup = Join-Path $directory 'previous.exe'
$rollback = Join-Path $directory 'failed.exe'
$replaced = $false

try {
    $previous = Get-Process -Id ([int]$env:DESKTOPNOTCH_UPDATE_PID) -ErrorAction SilentlyContinue
    if ($previous -and !$previous.WaitForExit(20000)) {
        throw 'DesktopNotch did not close.'
    }
    if ((Get-FileHash -LiteralPath $download -Algorithm SHA256).Hash -ne $env:DESKTOPNOTCH_UPDATE_HASH) {
        throw 'The downloaded file did not pass verification.'
    }
    [IO.File]::Replace($download, $target, $backup)
    $replaced = $true
    Start-Process -FilePath $target
    Remove-Item -LiteralPath $backup -ErrorAction SilentlyContinue
} catch {
    try {
        if ($replaced -and (Test-Path -LiteralPath $backup)) {
            [IO.File]::Replace($backup, $target, $rollback)
        }
        Start-Process -FilePath $target -ArgumentList '--update-failed'
    } catch {
        $shell = New-Object -ComObject WScript.Shell
        $null = $shell.Popup("DesktopNotch update failed. Recovery folder: $directory", 0, 'DesktopNotch', 16)
    }
} finally {
    foreach ($file in $download, $rollback) {
        Remove-Item -LiteralPath $file -ErrorAction SilentlyContinue
    }
    try { [IO.Directory]::Delete($directory) } catch {}
}
