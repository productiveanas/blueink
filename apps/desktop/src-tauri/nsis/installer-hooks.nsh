!macro NSIS_HOOK_POSTINSTALL
  ; Allow BlueInk on Private, Domain, and Public Wi-Fi/hotspot networks so nearby phones & laptops connect instantly
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlueInk Local Sharing"'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlueInk Local Sharing Desktop"'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlueInk Local Sharing Ports"'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlueInk Local Sharing Discovery"'
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="BlueInk Local Sharing" dir=in action=allow profile=any program="$INSTDIR\BlueInk.exe" enable=yes'
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="BlueInk Local Sharing Desktop" dir=in action=allow profile=any program="$INSTDIR\blueink-desktop.exe" enable=yes'
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="BlueInk Local Sharing Ports" dir=in action=allow profile=any protocol=TCP localport=80,4310 enable=yes'
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="BlueInk Local Sharing Discovery" dir=in action=allow profile=any protocol=UDP localport=4311,5353 enable=yes'

  ; Register "Send with BlueInk" in Windows Explorer right-click menu (HKLM for perMachine install)
  WriteRegStr HKLM "Software\Classes\*\shell\BlueInkSend" "" "Send with BlueInk"
  WriteRegStr HKLM "Software\Classes\*\shell\BlueInkSend" "Icon" "$INSTDIR\blueink-desktop.exe,0"
  WriteRegStr HKLM "Software\Classes\*\shell\BlueInkSend\command" "" '"$INSTDIR\blueink-desktop.exe" --send "%1"'
  WriteRegStr HKLM "Software\Classes\Directory\shell\BlueInkSend" "" "Send with BlueInk"
  WriteRegStr HKLM "Software\Classes\Directory\shell\BlueInkSend" "Icon" "$INSTDIR\blueink-desktop.exe,0"
  WriteRegStr HKLM "Software\Classes\Directory\shell\BlueInkSend\command" "" '"$INSTDIR\blueink-desktop.exe" --send "%1"'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlueInk Local Sharing"'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlueInk Local Sharing Desktop"'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlueInk Local Sharing Ports"'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlueInk Local Sharing Discovery"'
  DeleteRegKey HKLM "Software\Classes\*\shell\BlueInkSend"
  DeleteRegKey HKLM "Software\Classes\Directory\shell\BlueInkSend"
!macroend
