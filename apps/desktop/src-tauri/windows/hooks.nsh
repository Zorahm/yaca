; Yaca's own steps in the uninstaller, on top of Tauri's NSIS template.
;
; Tauri's "Delete the application data" checkbox removes the folders named
; after the bundle identifier (com.yaca.desktop), which hold the webview
; profile. Yaca keeps its settings and chats in %LOCALAPPDATA%\Yaca
; (registry::config_dir and store::location in yaca-core) and provider keys in
; the Windows Credential Manager, so the checkbox is extended here to both.
;
; Saved as UTF-8 with a BOM: without it NSIS reads the non-ASCII text below in
; the system's ANSI code page.

!macro NSIS_HOOK_POSTINSTALL
  ; Best-effort registration of the WFP loopback broker service when present
  ; and the installer runs elevated. Fails silently on per-user non-admin
  ; installs so offline AppContainer sandboxing still installs cleanly.
  ${If} ${FileExists} "$INSTDIR\yaca-net-broker.exe"
    Push $0
    nsExec::Exec `"$INSTDIR\yaca-net-broker.exe" install`
    Pop $0
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ${If} ${FileExists} "$INSTDIR\yaca-net-broker.exe"
      Push $0
      nsExec::Exec `"$INSTDIR\yaca-net-broker.exe" uninstall`
      Pop $0
    ${EndIf}
  ${EndIf}
  ; Asked before anything is removed. "No" turns the checkbox off, so the
  ; uninstall goes on and keeps the data, Tauri's part of it included.
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    Push $0
    Push $1
    ; The installer's own language is English only, so the warning follows
    ; the language of Windows instead. $0 is the primary id of the UI
    ; language, and each id below picks the message of the matching
    ; src/i18n dictionary; English is the fallback for every other language.
    System::Call 'kernel32::GetUserDefaultUILanguage() i .r0'
    IntOp $0 $0 & 0x3FF
    StrCpy $1 "All Yaca chats and settings will be permanently deleted:$\r$\n$LOCALAPPDATA\Yaca$\r$\n$\r$\nProvider keys will be removed from Windows Credential Manager too. The .yaca folders inside projects are kept.$\r$\n$\r$\nDelete everything?"
    ${If} $0 = 0x04 ; Chinese
      StrCpy $1 "Yaca 的全部聊天和设置将被永久删除：$\r$\n$LOCALAPPDATA\Yaca$\r$\n$\r$\n提供商的密钥也会从 Windows 凭据管理器中移除。项目内的 .yaca 文件夹会保留。$\r$\n$\r$\n要删除全部内容吗？"
    ${ElseIf} $0 = 0x07 ; German
      StrCpy $1 "Alle Chats und Einstellungen von Yaca werden endgültig gelöscht:$\r$\n$LOCALAPPDATA\Yaca$\r$\n$\r$\nDie Anbieterschlüssel werden ebenfalls aus der Windows-Anmeldeinformationsverwaltung entfernt. Die .yaca-Ordner in den Projekten bleiben erhalten.$\r$\n$\r$\nAlles löschen?"
    ${ElseIf} $0 = 0x0A ; Spanish
      StrCpy $1 "Todos los chats y ajustes de Yaca se eliminarán de forma permanente:$\r$\n$LOCALAPPDATA\Yaca$\r$\n$\r$\nLas claves de los proveedores también se eliminarán del Administrador de credenciales de Windows. Las carpetas .yaca dentro de los proyectos se conservan.$\r$\n$\r$\n¿Eliminar todo?"
    ${ElseIf} $0 = 0x0C ; French
      StrCpy $1 "Tous les chats et réglages de Yaca seront définitivement supprimés :$\r$\n$LOCALAPPDATA\Yaca$\r$\n$\r$\nLes clés des fournisseurs seront aussi supprimées du Gestionnaire d'identifiants Windows. Les dossiers .yaca dans les projets sont conservés.$\r$\n$\r$\nTout supprimer ?"
    ${ElseIf} $0 = 0x11 ; Japanese
      StrCpy $1 "Yaca のチャットと設定はすべて完全に削除されます:$\r$\n$LOCALAPPDATA\Yaca$\r$\n$\r$\nプロバイダーのキーも Windows の資格情報マネージャーから削除されます。プロジェクト内の .yaca フォルダーは残ります。$\r$\n$\r$\nすべて削除しますか？"
    ${ElseIf} $0 = 0x12 ; Korean
      StrCpy $1 "Yaca의 모든 채팅과 설정이 영구적으로 삭제됩니다:$\r$\n$LOCALAPPDATA\Yaca$\r$\n$\r$\n공급자 키도 Windows 자격 증명 관리자에서 삭제됩니다. 프로젝트 안의 .yaca 폴더는 그대로 남습니다.$\r$\n$\r$\n모두 삭제할까요?"
    ${ElseIf} $0 = 0x16 ; Portuguese
      StrCpy $1 "Todos os chats e configurações do Yaca serão excluídos permanentemente:$\r$\n$LOCALAPPDATA\Yaca$\r$\n$\r$\nAs chaves dos provedores também serão removidas do Gerenciador de Credenciais do Windows. As pastas .yaca dentro dos projetos são mantidas.$\r$\n$\r$\nExcluir tudo?"
    ${ElseIf} $0 = 0x19 ; Russian
      StrCpy $1 "Все чаты и настройки Yaca будут удалены безвозвратно:$\r$\n$LOCALAPPDATA\Yaca$\r$\n$\r$\nКлючи провайдеров тоже будут удалены из диспетчера учётных данных Windows. Папки .yaca внутри проектов останутся.$\r$\n$\r$\nУдалить всё?"
    ${EndIf}
    MessageBox MB_YESNO|MB_ICONEXCLAMATION|MB_DEFBUTTON2 "$1" /SD IDNO IDYES +2
    StrCpy $DeleteAppDataCheckboxState 0
    Pop $1
    Pop $0
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    SetShellVarContext current
    ; The folder name is CONFIG_DIR in yaca-core, not the product name: it
    ; must not move if the installer is ever renamed.
    RMDir /r "$LOCALAPPDATA\Yaca"
    ; Builds before 1.0.3 kept settings in Roaming.
    RMDir /r "$APPDATA\Yaca"
    ; Keys are stored as "<provider>.Yaca" (and "<provider>.edoC" by the build
    ; before the rename). Matched case-sensitively and to the end of the name,
    ; so that another program's entry that merely contains "yaca" survives.
    Push $0
    nsExec::Exec `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "& '$SYSDIR\cmdkey.exe' /list | ForEach-Object { if ($$_ -cmatch 'target=(\S+\.(Yaca|edoC))\s*$$') { & '$SYSDIR\cmdkey.exe' /delete:\"$$($$Matches[1])\" | Out-Null } }"`
    Pop $0
    Pop $0
  ${EndIf}
!macroend
