; Zusaetze zum Installer von Tauri.

; „Oeffnen mit -> Unforget“ fuer gaengige Bild- und Videoformate und PDF. Nur als Moeglichkeit (OpenWithProgids,
; Applications\…\SupportedTypes) – der Standard bleibt unberuehrt, den legt nur der Nutzer selbst fest.
; Unforget zeigt solche Dateien nur an und nimmt sie nicht in die Bibliothek.
!macro UF_OPENWITH EXT
  WriteRegStr SHCTX "Software\Classes\.${EXT}\OpenWithProgids" "Unforget.Datei" ""
  WriteRegStr SHCTX "Software\Classes\Applications\${MAINBINARYNAME}.exe\SupportedTypes" ".${EXT}" ""
!macroend
!macro UF_OPENWITH_DEL EXT
  DeleteRegValue SHCTX "Software\Classes\.${EXT}\OpenWithProgids" "Unforget.Datei"
!macroend

!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr SHCTX "Software\Classes\Unforget.Datei" "" "Unforget"
  WriteRegStr SHCTX "Software\Classes\Unforget.Datei\DefaultIcon" "" "$INSTDIR\${MAINBINARYNAME}.exe,0"
  WriteRegStr SHCTX "Software\Classes\Unforget.Datei\shell\open\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'
  WriteRegStr SHCTX "Software\Classes\Applications\${MAINBINARYNAME}.exe" "FriendlyAppName" "Unforget"
  WriteRegStr SHCTX "Software\Classes\Applications\${MAINBINARYNAME}.exe\shell\open\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'
  !insertmacro UF_OPENWITH jpg
  !insertmacro UF_OPENWITH jpeg
  !insertmacro UF_OPENWITH png
  !insertmacro UF_OPENWITH gif
  !insertmacro UF_OPENWITH webp
  !insertmacro UF_OPENWITH bmp
  !insertmacro UF_OPENWITH heic
  !insertmacro UF_OPENWITH heif
  !insertmacro UF_OPENWITH avif
  !insertmacro UF_OPENWITH tif
  !insertmacro UF_OPENWITH tiff
  !insertmacro UF_OPENWITH dng
  !insertmacro UF_OPENWITH mp4
  !insertmacro UF_OPENWITH mov
  !insertmacro UF_OPENWITH m4v
  !insertmacro UF_OPENWITH webm
  !insertmacro UF_OPENWITH 3gp
  !insertmacro UF_OPENWITH pdf
  ; Explorer neu einlesen lassen (SHCNE_ASSOCCHANGED)
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend

; Das Modell der Inhaltssuche (models\siglip2, ~330 MB) liegt nur im vollstaendigen Installer.
; Die kleinen Update-Pakete enthalten es nicht und lassen es beim Aktualisieren liegen (/UPDATE deinstalliert nicht).
; Beim echten Deinstallieren wird es deshalb hier mit entfernt - sonst bliebe es zurueck. Ebenso „Oeffnen mit“.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    RMDir /r "$INSTDIR\models\siglip2"
    RMDir "$INSTDIR\models"
    RMDir "$INSTDIR"
    !insertmacro UF_OPENWITH_DEL jpg
    !insertmacro UF_OPENWITH_DEL jpeg
    !insertmacro UF_OPENWITH_DEL png
    !insertmacro UF_OPENWITH_DEL gif
    !insertmacro UF_OPENWITH_DEL webp
    !insertmacro UF_OPENWITH_DEL bmp
    !insertmacro UF_OPENWITH_DEL heic
    !insertmacro UF_OPENWITH_DEL heif
    !insertmacro UF_OPENWITH_DEL avif
    !insertmacro UF_OPENWITH_DEL tif
    !insertmacro UF_OPENWITH_DEL tiff
    !insertmacro UF_OPENWITH_DEL dng
    !insertmacro UF_OPENWITH_DEL mp4
    !insertmacro UF_OPENWITH_DEL mov
    !insertmacro UF_OPENWITH_DEL m4v
    !insertmacro UF_OPENWITH_DEL webm
    !insertmacro UF_OPENWITH_DEL 3gp
    !insertmacro UF_OPENWITH_DEL pdf
    DeleteRegKey SHCTX "Software\Classes\Unforget.Datei"
    DeleteRegKey SHCTX "Software\Classes\Applications\${MAINBINARYNAME}.exe"
    System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  ${EndIf}
!macroend
