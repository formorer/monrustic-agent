# PLUGIN_NAME=WINDOWS_UPDATE_SERVICE
#
# Example plugin (Windows PowerShell): state of the Windows Update service.
$svc = Get-Service -Name wuauserv -ErrorAction SilentlyContinue
if (-not $svc) { Write-Output "Service wuauserv not found"; exit 3 }
if ($svc.Status -eq 'Running' -or $svc.StartType -eq 'Manual') {
    Write-Output "wuauserv is $($svc.Status) (start type $($svc.StartType))"
    exit 0
}
Write-Output "wuauserv is $($svc.Status) (start type $($svc.StartType))"
exit 1
