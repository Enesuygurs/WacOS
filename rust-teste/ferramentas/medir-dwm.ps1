# CPU e GPU 3D do WacOSShell e do DWM ao mesmo tempo (o DWM é quem recompõe o que o Shell apresenta). Só lê contadores.
# Uso: ferramentas\medir-dwm.ps1 -Segundos 30
param([int]$Segundos = 30)
$ps = @(Get-Process WacOSShell | Sort-Object WorkingSet64 -Descending | Select-Object -First 1) + @(Get-Process dwm | Select-Object -First 1)
$cpu0 = @{}
foreach ($p in $ps) { try { $cpu0[$p.Id] = $p.TotalProcessorTime.TotalMilliseconds } catch { $cpu0[$p.Id] = $null } }
$caminhos = $ps | ForEach-Object { "\GPU Engine(pid_$($_.Id)_*engtype_3D)\Utilization Percentage" }
$g = Get-Counter -Counter $caminhos -SampleInterval 1 -MaxSamples $Segundos -ErrorAction SilentlyContinue
foreach ($p in $ps) {
    $p.Refresh()
    $gm = ($g | ForEach-Object { ($_.CounterSamples | Where-Object { $_.Path -match "pid_$($p.Id)_" } | Measure-Object CookedValue -Sum).Sum } | Measure-Object -Average).Average
    $cpu = if ($null -ne $cpu0[$p.Id]) { "{0:N2}%" -f (($p.TotalProcessorTime.TotalMilliseconds - $cpu0[$p.Id]) / ($Segundos * 10)) } else { "(sem acesso)" }
    "{0} pid {1}: CPU {2} de um núcleo; GPU 3D média {3:N2}%" -f $p.Name, $p.Id, $cpu, $gm
}
