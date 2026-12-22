<#
.SYNOPSIS
    Installs synapse-rs for you and starts it each time you sign in to Windows, or undoes that.

.DESCRIPTION
    Copies target\release\synapse-rs.exe, synapse-rs-settings.exe and synapse_rs_effects.dll to
    %LOCALAPPDATA%\Programs\synapse-rs, so that rebuilding the project does not collide with the
    running program, adds "Synapse-rs Settings" to the Start menu, has Windows start the program when
    you sign in, and starts it at once. This needs no administrator rights. Run it again after
    rebuilding to update the copies.

    The third file has the effects for headsets that have none of their own. It does nothing until
    somebody installs the effects in the settings window, which needs an administrator.

    Synapse would keep changing the same devices. So the script also switches off that Synapse starts
    when you sign in, as the Task Manager does it. It does not stop a Synapse that runs, and it does
    not uninstall it. The surround sound needs THX's driver, which came with Synapse and stays.

    -Uninstall stops the program and removes all of this. If the script had switched off Synapse's
    start, it switches it on again. If the effects were installed, Windows asks an administrator to
    remove them. The settings stay, in %APPDATA%\synapse-rs.

.EXAMPLE
    pwsh -File scripts\autostart.ps1
#>
param([switch]$Uninstall)

$ErrorActionPreference = "Stop"
$Name = "synapse-rs"
$Files = "synapse-rs.exe", "synapse-rs-settings.exe", "synapse_rs_effects.dll"
$Dir = Join-Path $env:LOCALAPPDATA "Programs\$Name"
$Exe = Join-Path $Dir $Files[0]
$Window = Join-Path $Dir $Files[1]
# Where the effects are, if somebody installed them.
$Effects = Join-Path $env:ProgramFiles "$Name\synapse_rs_effects.dll"
$Shortcut = Join-Path ([Environment]::GetFolderPath("Programs")) "Synapse-rs Settings.lnk"
# What Windows starts at sign-in, and what of that is switched off in the Task Manager.
$Run = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
$Approved = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
# What Synapse 4 calls itself there, and as a process.
$Synapse = "RazerAppEngine"
# Left in $Dir when this script switched off Synapse's start, so that -Uninstall switches it on again.
$Marker = Join-Path $Dir "synapse-start-disabled"

function Get-Value([string]$Key, [string]$Value) {
    (Get-ItemProperty -Path $Key -Name $Value -ErrorAction SilentlyContinue).$Value
}

function Set-SynapseStart([bool]$Enabled) {
    # The first number says whether it is on, and the last eight since when it is off.
    $data = if ($Enabled) { [byte[]](2, 0, 0, 0) + [byte[]]::new(8) }
    else { [byte[]](3, 0, 0, 0) + [BitConverter]::GetBytes([DateTime]::Now.ToFileTime()) }
    if (-not (Test-Path $Approved)) { New-Item -Path $Approved -Force | Out-Null }
    Set-ItemProperty -Path $Approved -Name $Synapse -Value ([byte[]]$data) -Type Binary
}

# Only one copy of each program can run, wherever it was started. Stop them, so that they can be replaced or removed.
Get-Process -Name $Name -ErrorAction SilentlyContinue | ForEach-Object {
    # This stores the last changes in the mouse first.
    Start-Process -FilePath $_.Path -ArgumentList "--stop" -Wait
    if (-not $_.WaitForExit(1000)) { $_.Kill(); $_.WaitForExit(5000) | Out-Null }
}
Get-Process -Name "$Name-settings" -ErrorAction SilentlyContinue | ForEach-Object {
    $_.CloseMainWindow() | Out-Null
    if (-not $_.WaitForExit(5000)) { $_.Kill(); $_.WaitForExit(5000) | Out-Null }
}

if ($Uninstall) {
    if ((Test-Path $Effects) -and (Test-Path $Exe)) {
        # This comes first, because without the program nobody could remove them.
        Start-Process -FilePath $Exe -ArgumentList "--remove-effects" -Verb RunAs -WindowStyle Hidden -Wait
        if (Test-Path $Effects) { throw "The effects could not be removed, so everything stays installed." }
        Write-Host "Removed the effects from Windows."
    }
    foreach ($key in $Run, $Approved) { Remove-ItemProperty -Path $key -Name $Name -ErrorAction SilentlyContinue }
    if ((Test-Path $Marker) -and (Get-Value $Run $Synapse)) {
        Set-SynapseStart $true
        Write-Host "Synapse starts when you sign in again."
    }
    if (Test-Path $Shortcut) { Remove-Item -Force $Shortcut }
    if (Test-Path $Dir) { Remove-Item -Recurse -Force $Dir }
    Write-Host "Removed synapse-rs."
    $settings = Join-Path $env:APPDATA $Name
    if (Test-Path $settings) { Write-Host "Your settings are still in $settings." }
    return
}

$build = Join-Path $PSScriptRoot "..\target\release"
foreach ($file in $Files) {
    if (-not (Test-Path (Join-Path $build $file))) {
        throw "$(Join-Path $build $file) not found; build it first with: cargo build --release"
    }
}
New-Item -ItemType Directory -Force -Path $Dir | Out-Null
foreach ($file in $Files) {
    # A stopped program can hold its file for a moment.
    for ($try = 1; ; $try++) {
        try {
            Copy-Item -Path (Join-Path $build $file) -Destination (Join-Path $Dir $file) -Force
            break
        } catch {
            if ($try -ge 10) { throw }
            Start-Sleep -Milliseconds 500
        }
    }
}
Write-Host "Copied the programs to $Dir."

$link = (New-Object -ComObject WScript.Shell).CreateShortcut($Shortcut)
$link.TargetPath = $Window
$link.WorkingDirectory = $Dir
$link.Description = "Buttons, macros, sensitivity, surround sound and microphone of Razer devices and other headsets"
$link.Save()
Write-Host "Added 'Synapse-rs Settings' to the Start menu."

Set-ItemProperty -Path $Run -Name $Name -Value "`"$Exe`"" -Type String
Remove-ItemProperty -Path $Approved -Name $Name -ErrorAction SilentlyContinue
Write-Host "The program starts when you sign in."

if (Get-Value $Run $Synapse) {
    $approval = Get-Value $Approved $Synapse
    # An odd number means that it is switched off already.
    if (-not $approval -or $approval[0] % 2 -eq 0) {
        Set-SynapseStart $false
        New-Item -ItemType File -Force -Path $Marker | Out-Null
        Write-Host "Synapse does not start when you sign in any more."
    }
}
if (Get-Process -Name $Synapse -ErrorAction SilentlyContinue) {
    Write-Warning "Synapse is running, and both would change the devices. Quit it with its icon next to the clock."
}

Start-Process -FilePath $Exe -WorkingDirectory $Dir
Write-Host "Started it. Its log: $(Join-Path $Dir "$Name.log")"
