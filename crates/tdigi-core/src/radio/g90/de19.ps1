# Map MMDevice endpoint IDs and WCH COM ports to their immediate physical USB hub.
$ErrorActionPreference = 'SilentlyContinue'
function ParentOf($id) {
    (Get-PnpDeviceProperty -InstanceId $id -KeyName DEVPKEY_Device_Parent).Data
}
foreach ($dev in (Get-PnpDevice -PresentOnly -Class AudioEndpoint,Ports)) {
    $id = $dev.InstanceId
    if ($dev.Class -eq 'Ports' -and $dev.FriendlyName -match '\((COM[0-9]+)\)') {
        $endpoint = $Matches[1]
    } elseif ($id -match '^SWD\\MMDEVAPI\\(\{.+)$') {
        $endpoint = $Matches[1]
    } else { continue }
    for ($i = 0; $i -lt 8 -and $id; $i++) {
        if ($id -match '^USB\\VID_' -and $id -notmatch '&MI_') {
            if ($dev.Class -eq 'Ports' -and $id -notmatch '^USB\\VID_1A86&') { break }
            $hub = ParentOf $id
            if ($hub -match '^USB\\VID_') {
                if ($dev.Class -eq 'Ports') { "$hub|$endpoint" }
                else { "$hub|$id|$endpoint" }
            }
            break
        }
        $id = ParentOf $id
    }
}
