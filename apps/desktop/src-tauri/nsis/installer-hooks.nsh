!macro NSIS_HOOK_POSTINSTALL
  ; Allow BlueInk on private Wi-Fi networks so nearby phones & laptops connect instantly
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlueInk Local Sharing"'
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="BlueInk Local Sharing" dir=in action=allow profile=private,domain program="$INSTDIR\BlueInk.exe" enable=yes'
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="BlueInk Local Sharing Ports" dir=in action=allow profile=private,domain protocol=TCP localport=80,4310 enable=yes'
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="BlueInk Local Sharing Discovery" dir=in action=allow profile=private,domain protocol=UDP localport=4311,5353 enable=yes'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlueInk Local Sharing"'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlueInk Local Sharing Ports"'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlueInk Local Sharing Discovery"'
!macroend
