# Run as Administrator to allow OnePlus -> Windows LAN/Tailscale traffic
$ErrorActionPreference = "Stop"

$rules = @(
    @{ Name = "TransFile HTTP Receiver (TCP 8787)"; Protocol = "TCP"; Port = 8787 },
    @{ Name = "TransFile LAN Discovery (UDP 8788)"; Protocol = "UDP"; Port = 8788 }
)

foreach ($r in $rules) {
    $existing = Get-NetFirewallRule -DisplayName $r.Name -ErrorAction SilentlyContinue
    if ($existing) {
        Remove-NetFirewallRule -DisplayName $r.Name
    }
    New-NetFirewallRule `
        -DisplayName $r.Name `
        -Direction Inbound `
        -Action Allow `
        -Protocol $r.Protocol `
        -LocalPort $r.Port `
        -Profile Private | Out-Null
    Write-Host "Added firewall rule: $($r.Name)"
}

Write-Host "Done! Note: Make sure your Windows Wi-Fi network profile is set to Private (not Public)."
