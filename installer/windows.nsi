; The Windows installer. Built by `cargo xtask dist`, which passes
; VERSION, ROOT (the repository), PDFIUM (the unpacked PDFium build) and OUTFILE.
; Installs for the current user without elevation.

Unicode true
ManifestDPIAware true
ManifestDPIAwareness PerMonitorV2
SetCompressor /SOLID lzma
RequestExecutionLevel user

!include MUI2.nsh
!include LogicLib.nsh
!include nsDialogs.nsh

!define PRODUCT "Abstrack"
!define EXE "abstrack.exe"
!define BUNDLEID "app.abstrack.desktop"
!define PDF_PROGID "Abstrack.PDF"
; These keys are where installed copies have always been recorded: a new
; version finds the earlier one through them and replaces it in place.
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT}"
!define LOCATIONKEY "Software\abstrack\${PRODUCT}"

Name "${PRODUCT}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\${PRODUCT}"
InstallDirRegKey HKCU "${LOCATIONKEY}" ""
BrandingText " "

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${PRODUCT}"
VIAddVersionKey "FileDescription" "${PRODUCT}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" ""

!define MUI_ICON "${ROOT}\app\icons\icon.ico"
!define MUI_UNICON "${ROOT}\app\icons\icon.ico"

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
; The finish page has one spare checkbox, meant for a readme.
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "$(DesktopShortcut)"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION CreateDesktopShortcut
!insertmacro MUI_PAGE_FINISH

Var DeleteDataBox
Var DeleteData
!define MUI_PAGE_CUSTOMFUNCTION_SHOW un.ConfirmShow
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE un.ConfirmLeave
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

; The first language is used when the system's is neither.
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Japanese"

LangString AppRunning ${LANG_ENGLISH} "${PRODUCT} is running. Close it, then choose Retry."
LangString AppRunning ${LANG_JAPANESE} "${PRODUCT} が起動しています。閉じてから「再試行」を選んでください。"
LangString DesktopShortcut ${LANG_ENGLISH} "Create a desktop shortcut"
LangString DesktopShortcut ${LANG_JAPANESE} "デスクトップにショートカットを作成する"
LangString DeleteAppData ${LANG_ENGLISH} "Delete the settings and the list of recent files"
LangString DeleteAppData ${LANG_JAPANESE} "設定と最近使ったファイルの一覧も削除する"

; The program file cannot be replaced or removed while it runs, and it can
; be opened for writing only when it does not.
!macro WaitUntilClosed
  ${If} ${FileExists} "$INSTDIR\${EXE}"
    ${Do}
      ClearErrors
      FileOpen $0 "$INSTDIR\${EXE}" a
      ${IfNot} ${Errors}
        FileClose $0
        ${ExitDo}
      ${EndIf}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(AppRunning)" /SD IDCANCEL IDRETRY +2
      Abort
    ${Loop}
  ${EndIf}
!macroend

; Makes Explorer read the file associations again.
!macro RefreshAssociations
  System::Call "shell32::SHChangeNotify(i 0x08000000, i 0x1000, p 0, p 0)"
!macroend

Section "Install"
  SetOutPath "$INSTDIR"
  !insertmacro WaitUntilClosed

  File "${ROOT}\target\release\${EXE}"
  File "${PDFIUM}\bin\pdfium.dll"
  File "${ROOT}\app\icons\pdf.ico"
  SetOutPath "$INSTDIR\licenses"
  File "/oname=THIRD-PARTY-NOTICES.txt" "${ROOT}\licenses\THIRD-PARTY-NOTICES-windows.txt"
  SetOutPath "$INSTDIR\licenses\pdfium"
  File "${PDFIUM}\LICENSE"
  File "${PDFIUM}\licenses\*.*"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Versions that displayed through WebView2 left its profile here.
  RMDir /r "$LOCALAPPDATA\${BUNDLEID}\EBWebView"

  WriteRegStr HKCU "${LOCATIONKEY}" "" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayName" "${PRODUCT}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayIcon" "$\"$INSTDIR\${EXE}$\""
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTKEY}" "Publisher" "abstrack"
  WriteRegStr HKCU "${UNINSTKEY}" "InstallLocation" "$\"$INSTDIR$\""
  WriteRegStr HKCU "${UNINSTKEY}" "UninstallString" "$\"$INSTDIR\uninstall.exe$\""
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoRepair" 1
  SectionGetSize 0 $0
  WriteRegDWORD HKCU "${UNINSTKEY}" "EstimatedSize" $0

  CreateShortcut "$SMPROGRAMS\${PRODUCT}.lnk" "$INSTDIR\${EXE}"

  ; Lists the program under "Open with" for PDF files without taking over
  ; the default, which stays the user's choice.
  WriteRegStr HKCU "Software\Classes\${PDF_PROGID}" "" "PDF Document"
  WriteRegStr HKCU "Software\Classes\${PDF_PROGID}\DefaultIcon" "" '"$INSTDIR\pdf.ico",0'
  WriteRegStr HKCU "Software\Classes\${PDF_PROGID}\shell\open\command" "" '"$INSTDIR\${EXE}" "%1"'
  WriteRegStr HKCU "Software\Classes\.pdf\OpenWithProgids" "${PDF_PROGID}" ""
  !insertmacro RefreshAssociations
SectionEnd

Function CreateDesktopShortcut
  CreateShortcut "$DESKTOP\${PRODUCT}.lnk" "$INSTDIR\${EXE}"
FunctionEnd

; Adds the checkbox for the settings to the confirmation page, which has no
; place for one of its own.
Function un.ConfirmShow
  FindWindow $1 "#32770" "" $HWNDPARENT
  System::Call "user32::GetDpiForWindow(p r1) i .r2"
  IntOp $5 100 * $2
  IntOp $6 400 * $2
  IntOp $7 25 * $2
  IntOp $5 $5 / 96
  IntOp $6 $6 / 96
  IntOp $7 $7 / 96
  System::Call 'user32::CreateWindowEx(i ${__NSD_CheckBox_EXSTYLE}, w "${__NSD_CheckBox_CLASS}", w "$(DeleteAppData)", i ${__NSD_CheckBox_STYLE}, i 0, i r5, i r6, i r7, p r1, p 0, p 0, p 0) p .s'
  Pop $DeleteDataBox
  SendMessage $HWNDPARENT ${WM_GETFONT} 0 0 $1
  SendMessage $DeleteDataBox ${WM_SETFONT} $1 1
FunctionEnd

Function un.ConfirmLeave
  SendMessage $DeleteDataBox ${BM_GETCHECK} 0 0 $DeleteData
FunctionEnd

Section "Uninstall"
  !insertmacro WaitUntilClosed

  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\pdfium.dll"
  Delete "$INSTDIR\pdf.ico"
  Delete "$INSTDIR\uninstall.exe"
  RMDir /r "$INSTDIR\licenses"
  RMDir "$INSTDIR"

  Delete "$SMPROGRAMS\${PRODUCT}.lnk"
  Delete "$DESKTOP\${PRODUCT}.lnk"

  DeleteRegKey HKCU "${UNINSTKEY}"
  DeleteRegValue HKCU "Software\Classes\.pdf\OpenWithProgids" "${PDF_PROGID}"
  DeleteRegKey HKCU "Software\Classes\${PDF_PROGID}"
  !insertmacro RefreshAssociations

  ${If} $DeleteData = 1
    DeleteRegKey HKCU "${LOCATIONKEY}"
    DeleteRegKey /ifempty HKCU "Software\abstrack"
    RMDir /r "$APPDATA\${BUNDLEID}"
    RMDir /r "$LOCALAPPDATA\${BUNDLEID}"
  ${EndIf}
SectionEnd
