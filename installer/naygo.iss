; Naygo — script de Inno Setup. Genera el instalador (setup.exe).
; Copyright (c) 2026 Nicolás Groth / ISGroth. MIT License.
;
; La versión se inyecta desde scripts/build-release.ps1 con /DMyAppVersion=...
; (fuente única: el Cargo.toml del workspace). El default de abajo es solo para
; compilar el .iss a mano sin el script.
;
; Con /DInternal genera el instalador de la versión interna: otra aplicación para Windows, con su
; carpeta, sus accesos y su desinstalador. No ofrece lo que se registra una sola vez por equipo.

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif

#ifdef Internal
  #define MyAppName "Naygo (interna)"
  #define MyAppGuid "{{C41D7F0E-6A52-4B8D-8E37-5D90B2F6A1C3}}"
  #define MySuffix "-interna"
#else
  #define MyAppName "Naygo"
  #define MyAppGuid "{{B7E6A4C2-1F3D-4E9B-9C2A-A1B2C3D4E5F6}}"
  #define MySuffix ""
#endif
#define MyAppPublisher "ISGroth"
#define MyAppURL "https://github.com/nicolasgroth/explorador_archivos_naygo"
#define MyAppExe "naygo.exe"

[Setup]
; AppId fijo: identifica el producto para upgrades/desinstalación (NO cambiar entre versiones).
AppId={#MyAppGuid}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
; Mantener explícitamente el directorio, tareas e idioma del instalador anterior. Junto con el
; AppId fijo, esto convierte una ejecución posterior del setup en una actualización in-place.
UsePreviousAppDir=yes
UsePreviousTasks=yes
UsePreviousLanguage=yes
; Modo elegible: el asistente pregunta "para mí" (sin admin) o "para todos" (admin).
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..\dist
OutputBaseFilename=Naygo-{#MyAppVersion}-setup{#MySuffix}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
; Imágenes del asistente (BMP generados desde logo_naygo.png por el script de build).
WizardImageFile=wizard-large.bmp
WizardSmallImageFile=wizard-small.bmp
LicenseFile=..\LICENSE
SetupIconFile=..\assets\icons\naygo_icon.ico
UninstallDisplayIcon={app}\{#MyAppExe}
; Si Naygo está corriendo durante un update, ofrecer cerrarlo antes de reemplazar
; el .exe (evita el error "archivo en uso"). No reiniciar la app automáticamente.
CloseApplications=force
RestartApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "de"; MessagesFile: "compiler:Languages\German.isl"
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"
Name: "it"; MessagesFile: "compiler:Languages\Italian.isl"
Name: "pt"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"

[CustomMessages]
; Los CustomMessages deben existir para CADA idioma de [Languages] (en/es/de/fr/it/pt/ja);
; si falta uno, Inno cae al inglés y avisa con un warning al compilar el instalador.
en.StartupWin=Start Naygo when Windows starts
es.StartupWin=Iniciar Naygo al arrancar Windows
de.StartupWin=Naygo beim Start von Windows ausführen
fr.StartupWin=Lancer Naygo au démarrage de Windows
it.StartupWin=Avvia Naygo all'avvio di Windows
pt.StartupWin=Iniciar o Naygo ao iniciar o Windows
ja.StartupWin=Windows の起動時に Naygo を起動する
en.OpenWithFolders=Register Naygo in 'Open with' for folders
es.OpenWithFolders=Registrar Naygo en 'Abrir con' para carpetas
de.OpenWithFolders=Naygo unter „Öffnen mit" für Ordner registrieren
fr.OpenWithFolders=Enregistrer Naygo dans « Ouvrir avec » pour les dossiers
it.OpenWithFolders=Registra Naygo in "Apri con" per le cartelle
pt.OpenWithFolders=Registrar o Naygo em "Abrir com" para pastas
ja.OpenWithFolders=フォルダーの「プログラムから開く」に Naygo を登録する
en.CtxMenuFolders=Add 'Open in Naygo' to the folder context menu
es.CtxMenuFolders=Agregar 'Abrir en Naygo' al menú contextual de carpetas
de.CtxMenuFolders=„In Naygo öffnen" zum Kontextmenü von Ordnern hinzufügen
fr.CtxMenuFolders=Ajouter « Ouvrir dans Naygo » au menu contextuel des dossiers
it.CtxMenuFolders=Aggiungi "Apri in Naygo" al menu contestuale delle cartelle
pt.CtxMenuFolders=Adicionar "Abrir no Naygo" ao menu de contexto das pastas
ja.CtxMenuFolders=フォルダーの右クリックメニューに「Naygo で開く」を追加する
en.AppLangPage=Naygo language
es.AppLangPage=Idioma de Naygo
de.AppLangPage=Naygo-Sprache
fr.AppLangPage=Langue de Naygo
it.AppLangPage=Lingua di Naygo
pt.AppLangPage=Idioma do Naygo
ja.AppLangPage=Naygo の言語
en.AppLangPrompt=Choose the language Naygo will start in:
es.AppLangPrompt=Elige el idioma con el que Naygo se iniciará:
de.AppLangPrompt=Wählen Sie die Sprache, in der Naygo startet:
fr.AppLangPrompt=Choisissez la langue de démarrage de Naygo :
it.AppLangPrompt=Scegli la lingua con cui verrà avviato Naygo:
pt.AppLangPrompt=Escolha o idioma com que o Naygo será iniciado:
ja.AppLangPrompt=Naygo を起動する言語を選んでください：
en.DebugSymbols=Install debugging symbols (only for crash diagnostics)
es.DebugSymbols=Instalar símbolos de depuración (solo para diagnosticar fallos)
de.DebugSymbols=Debugsymbole installieren (nur für Absturzdiagnosen)
fr.DebugSymbols=Installer les symboles de débogage (diagnostic de crash uniquement)
it.DebugSymbols=Installa simboli di debug (solo per diagnosticare arresti anomali)
pt.DebugSymbols=Instalar símbolos de depuração (somente para diagnóstico de falhas)
ja.DebugSymbols=デバッグ シンボルをインストールする（クラッシュ診断専用）

[Tasks]
; Acceso directo en el escritorio (marcado por defecto vía el grupo estándar).
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
; Iniciar con Windows (desmarcada por defecto).
Name: "startupwin"; Description: "{cm:StartupWin}"; Flags: unchecked
#ifndef Internal
; Integraciones opcionales con el shell (desmarcadas por defecto).
Name: "openwith"; Description: "{cm:OpenWithFolders}"; Flags: unchecked
Name: "ctxmenu"; Description: "{cm:CtxMenuFolders}"; Flags: unchecked
#endif
; El PDB pesa cientos de MB: solo quien vaya a analizar un crash lo necesita.
Name: "debugsymbols"; Description: "{cm:DebugSymbols}"; Flags: unchecked

[Files]
; Único ejecutable (CRT estático + assets embebidos), licencia y readme.
Source: "..\target\release\{#MyAppExe}"; DestDir: "{app}"; Flags: ignoreversion
; Símbolos opcionales: el PDB permite backtraces simbolizados, pero no es necesario para usar Naygo.
Source: "..\target\release\naygo.pdb"; DestDir: "{app}"; Flags: ignoreversion; Tasks: debugsymbols
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD-PARTY-NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; Menú Inicio siempre; escritorio si se marcó la tarea.
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExe}"
Name: "{group}\Desinstalar {#MyAppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExe}"; Tasks: desktopicon

[Registry]
; Iniciar con Windows (clave Run del usuario). El flag --tray es ADVISORY: la app solo arranca
; minimizada si en tiempo de ejecución `autostart_minimized` (default true) Y la bandeja están
; activos; si el usuario desactiva la bandeja, --tray es un no-op inofensivo (no esconde una
; ventana sin bandeja). Ver should_quit_on_close / start_in_tray en la app. El nombre del valor es
; el que usa la app (autostart.rs).
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#MyAppName}"; ValueData: """{app}\{#MyAppExe}"" --tray"; Flags: uninsdeletevalue; Tasks: startupwin
#ifndef Internal
; "Abrir con" (NO predeterminado): registra el ProgId y lo lista para carpetas.
Root: HKA; Subkey: "Software\Classes\Naygo.Folder"; ValueType: string; ValueData: "Carpeta en Naygo"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Naygo.Folder\shell\open\command"; ValueType: string; ValueData: """{app}\{#MyAppExe}"" ""%1"""; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Directory\OpenWithProgids"; ValueType: string; ValueName: "Naygo.Folder"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
; Menú contextual "Abrir en Naygo" en carpetas y en el fondo de carpeta. %V = la carpeta.
Root: HKA; Subkey: "Software\Classes\Directory\shell\Naygo"; ValueType: string; ValueData: "Abrir en Naygo"; Flags: uninsdeletekey; Tasks: ctxmenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\Naygo"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\{#MyAppExe}"; Tasks: ctxmenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\Naygo\command"; ValueType: string; ValueData: """{app}\{#MyAppExe}"" ""%V"""; Flags: uninsdeletekey; Tasks: ctxmenu
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\Naygo"; ValueType: string; ValueData: "Abrir en Naygo"; Flags: uninsdeletekey; Tasks: ctxmenu
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\Naygo\command"; ValueType: string; ValueData: """{app}\{#MyAppExe}"" ""%V"""; Flags: uninsdeletekey; Tasks: ctxmenu
#endif

[Run]
; Página final: ofrecer ejecutar Naygo.
Filename: "{app}\{#MyAppExe}"; Description: "{cm:LaunchProgram,{#MyAppName}}"; Flags: nowait postinstall skipifsilent

[Code]
var
  LangPage: TInputOptionWizardPage;

#ifndef Internal
{ En la versión interna no: --shutdown le llega a la instancia que esté abierta, que puede ser la
  normal. Ahí basta con CloseApplications, que solo cierra el ejecutable que se va a reemplazar. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
  InstalledExe: String;
begin
  Result := '';
  InstalledExe := ExpandConstant('{app}\{#MyAppExe}');
  { Las versiones nuevas reciben este comando por la instancia única y guardan sesión antes de
    salir. Para versiones antiguas que aún no lo conocen, CloseApplications=force queda como
    respaldo acotado al ejecutable que Restart Manager detectó usando el archivo a reemplazar. }
  if FileExists(InstalledExe) then
  begin
    Exec(InstalledExe, '--shutdown', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    Sleep(500);
  end;
end;
#endif

function NaygoLangId(Index: Integer): String;
begin
  case Index of
    0: Result := 'en';
    1: Result := 'es';
    2: Result := 'de';
    3: Result := 'fr';
    4: Result := 'it';
    5: Result := 'pt';
    6: Result := 'ja';
    7: Result := 'hi';
    8: Result := 'ko';
    9: Result := 'zh';
  else Result := 'en';
  end;
end;

// Mapea el LangID primario de Windows (GetUILanguage and $3FF) a un índice de NaygoLangId.
function DetectWindowsLangIndex(): Integer;
var prim: Integer;
begin
  prim := GetUILanguage() and $3FF;
  case prim of
    $09: Result := 0; // inglés
    $0A: Result := 1; // español
    $07: Result := 2; // alemán
    $0C: Result := 3; // francés
    $10: Result := 4; // italiano
    $16: Result := 5; // portugués
    $11: Result := 6; // japonés
    $39: Result := 7; // hindi
    $12: Result := 8; // coreano
    $04: Result := 9; // chino
  else Result := 0;
  end;
end;

procedure InitializeWizard();
begin
  LangPage := CreateInputOptionPage(wpSelectTasks,
    ExpandConstant('{cm:AppLangPage}'), '',
    ExpandConstant('{cm:AppLangPrompt}'), True, False);
  LangPage.Add('English');
  LangPage.Add('Español (Spanish)');
  LangPage.Add('Deutsch (German)');
  LangPage.Add('Français (French)');
  LangPage.Add('Italiano (Italian)');
  LangPage.Add('Português (Portuguese)');
  LangPage.Add('日本語 (Japanese)');
  LangPage.Add('हिन्दी (Hindi)');
  LangPage.Add('한국어 (Korean)');
  LangPage.Add('中文 (Chinese)');
  LangPage.SelectedValueIndex := DetectWindowsLangIndex();
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  path, content, lang: String;
begin
  if CurStep = ssPostInstall then
  begin
    path := ExpandConstant('{app}\settings.json');
    if not FileExists(path) then
    begin
      lang := NaygoLangId(LangPage.SelectedValueIndex);
      { El "version" DEBE coincidir con core::config::CONFIG_VERSION (hoy 2). Si esa constante
        sube, actualizar este número: un settings.json con versión desfasada se descarta y la app
        arranca con defaults (ignorando el idioma elegido aquí). El resto de campos los completa la
        app por #[serde(default)]; con version+language basta. }
      content := '{' + #13#10 + '  "version": 2,' + #13#10 +
                 '  "language": "' + lang + '"' + #13#10 + '}';
      SaveStringToFile(path, content, False);
    end;
  end;
end;
