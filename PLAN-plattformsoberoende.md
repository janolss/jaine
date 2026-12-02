# JAIne på macOS och Windows – genomförandeplan

Datum: 2026-12-02. Underlag: `janolss/jaine` på `main` = `b864220` ("Tray app, new simple web
layout, followed changes and approve-all (#129)"), dvs. de ursprungliga 120 filerna plus de 66
filer som #129 ändrade eller lade till (bl.a. hela `tray/`), samt paketeringsskripten i
`janolss/modelM8` (läsklon). Påståenden märkta **[verifierat]** har körts eller mätts; resten är
läst ur koden med fil och rad angiven.

**Ändrat efter #129 och beslutet om release/uppdateringar:** osignerade tray-paket publiceras, Windows- och macOS-byggena signeras med en Tauri-uppdateringsnyckel och tray-appen uppdaterar sig automatiskt på båda OS (3.5, jämförelse med `janolss/rawlabelprint`); agentens datakatalog på Windows blir `%LOCALAPPDATA%\JAIne\Data` för att inte krocka med NSIS-installationen. Tidigare ändringar efter #129: ny tray-app (spår T), befintlig `web --no-browser` /
`JAINE_NO_BROWSER` ersätter det tidigare föreslagna `JAINE_OPEN_BROWSER`, pluginet byggs och
paketeras nu i CI mot en hämtad Extension Framework-JAR (spår K/L förenklas), agenten vägrar en
andra webbagent (`settings_store::running_agent`, Unix-only processkontroll), och den nya filen
`web-last-choice.json` använder samma privata lagring.

**Avgränsning:** målet är macOS och Windows. Linux är inget mål. Det befintliga Linux-CI-jobbet
(`agent-linux-ci.yml`) lämnas orört: Unix-koden delas med macOS, så jobbet fortsätter att fånga
regressioner gratis. Ingen ny Linux-funktion byggs, och Linux ingår inte i releaser. Vill ni ta bort
jobbet helt är det en separat enradsbeslut som inte påverkar planen.

---

## Genomförandestatus

**Fas 0 – genomförd (commit "Add the platform layer…").** Verifierat här: `cargo fmt --check`,
`cargo clippy --all-targets -- -D warnings` på värden (Linux/Unix) **och** på `x86_64-pc-windows-gnu`
(korskompilering, inkl. tester och exempel), 342 av 343 enhetstester, 21 integrationstester, 37
Python- och 187 JS-tester gröna. Det enda röda testet,
`saved_chats::tests::a_removed_chat_stays_removed_and_a_failed_removal_keeps_saving`, förutsätter att
processen inte är root (skrivskydd på katalog ignoreras för root) och faller därför i den här
containern; det är oberoende av fas 0. **Inte verifierat:** att något körs på Windows – ingen
Windows-maskin finns här, så `agent-windows-ci.yml` har aldrig körts och Windows-testerna har inte
bedömts. Fas 0 räknas därför som klar först när det jobbet har körts (pull request eller push till
`main`).

Avvikelser från texten i avsnitt 5:
- **5.4 (testfiler):** bara `session_disk.rs`-testerna flyttades (`session_disk_tests.rs`), eftersom
  den filen skrevs om. Övriga `mod tests` ligger kvar: i varje fil har samma spår äganderätt över
  produktionskod och tester, så uppdelningen skulle bara ha skapat mer flytt utan att förhindra
  konflikter. (`sessions.rs` persistence_tests ägs av B1, produktionskoden i filen av ingen.)
- **`W-`-markeringar (5.6 punkt 17)** sattes inte, eftersom vilka tester som faller på Windows inte
  går att avgöra utan körning. `cargo test`-steget i Windows-jobbet har `continue-on-error`; spåren
  markerar tester när jobbet visar vilka. Dödkod som bara uppstår på Windows (de ännu inte
  portabla lagringsmodulerna) är dämpad med `#![cfg_attr(not(unix), allow(dead_code))]`, märkt
  `W-B1/B3`.
- **`EnvProfile`** blev `Modelm8`, `Diagnostics`, `CopilotRuntime { dir, interactive }` och
  `CopilotLogin { home, state }`, eftersom de fyra start-lägena som finns i koden i dag behöver
  precis de värdena (testade i `platform/process/unix.rs`).
- **`--stop-on-stdin-close`** är redan implementerad i `platform/shell/mod.rs` (en läsartråd tills
  EOF) i stället för att vänta på spår E; E6 återstår för test på båda OS.
- **`process::apply_base_env` för Windows** är en första version (miljön enligt 3.1), inte bara en
  stubb; C3 granskar den.
- `ProcessTree` har ingen `Drop`; `RuntimeGroup` i `copilot.rs` behåller sin egen, så beteendet är
  oförändrat.
- Windows-implementationerna av `private_fs` och `trust` är stubbar som vägrar (säkert fel), enligt
  planen. `is_alive`, `open_browser`, `shutdown_signal` och `home_dir` är riktiga.

---

## 1. Läget idag – vad som faktiskt går sönder

### 1.1 Verifierade fel och fakta

| # | Fynd | Bevis |
|---|---|---|
| V1 | **Agenten kompilerar inte för Windows.** | **[verifierat, även på `b864220`]** `cargo +1.98.1 check --target x86_64-pc-windows-gnu --all-targets` → `error[E0425]: cannot find value create_parents in module crate::session_disk` i `src/config.rs:255`. #129 ändrade inget av detta. |
| V2 | Testbygget för Windows faller också. | **[verifierat]** samma körning: `src/mcp.rs:2562` anropar `wait_for_state` som bara finns under `#[cfg(unix)]`. |
| V3 | Clippy `-D warnings` skulle fälla Windows även efter V1/V2. | **[verifierat]** oanvända importer `src/session_disk.rs:2-4`, oåtkomlig kod `src/copilot.rs:1788`, oanvända variabler `deadline`/`timing`/`directory` `src/copilot.rs:1756-1779`. |
| V4 | Windows-bygget kräver en C-kompilator för `aws-lc-sys` (via `reqwest`/`rustls`). | **[verifierat]** utan `x86_64-w64-mingw32-gcc` stoppar bygget i `aws-lc-sys v0.47.0`; med mingw går det vidare. |
| V5 | `std::fs::File::lock()/try_lock()/unlock()` är stabila i 1.98.1 och fungerar på Windows. | **[verifierat]** testprogram kört (Unix) och korskompilerat (Windows). Ersätter all `libc::flock`. |
| V6 | Copilot CLI 1.0.117 finns för Windows. | **[verifierat]** HTTP 200 för `copilot-win32-x64.zip`, `copilot-win32-arm64.zip` och `copilot-darwin-x64.tar.gz`. Ingen `win32-*.tar.gz`. |
| V7 | Kontrollsummor för Windows x64-CLI:n. | **[verifierat]** `copilot-win32-x64.zip` = `57a7101fb6d7e3fc43b34f35c58a527c2a42762fb493a75630a17a47c3f115e7`, enda medlem `copilot.exe` = `2cb31175c781ab41a46ae6916c7332d9f05dca3fe298aaa29c8b71b7e11b9734`. (macOS arm64 finns redan i `scripts/fetch_copilot.py`.) |
| V8 | modelM8 har inget Windows-paket. | **[verifierat]** `modelM8/scripts/package-runtime.mjs` känner bara `macos-arm64` och `linux-x64`; startfilen `bin/modelm8` är ett `#!/bin/sh`-skript som kör `runtime/node app/dist/index.js` med `MODELM8_ENV=production`. |
| V9 | `windows-sys 0.61.2` finns redan i `Cargo.lock` (via `copilot-sdk` och `mio`). | **[verifierat]** `cargo tree -i windows-sys@0.61.2 --target x86_64-pc-windows-gnu`. Att lägga till den som direkt beroende ger minimal låsfilsändring. |
| V10 | Tray-appen (`tray/`) är byggd enbart för macOS och kan inte kompilera för Windows. | Läst: `runtime.rs` använder `std::os::unix::fs::DirBuilderExt` och `/usr/bin/ditto`; `supervisor.rs` använder `libc::kill(SIGTERM/SIGKILL)` och `/bin/ps` utan `cfg`; `lib.rs` hårdkodar `Library/Application Support/JAIne/{runtime,Data}`, `MacosLauncher` och Unix-signaler via `signal-hook`; `tauri.conf.json` buntar bara `app,dmg`; `tray-ci.yml` kör bara `macos-15`. Verktygskedjan är 1.100.0 (agenten 1.98.1). `icons/icon.ico` finns redan. |
| V11 | Extension Framework-JAR:en kan hämtas i CI. | Läst: `plugin/scripts/fetch-ef.sh` hämtar `ExtensionFrameworkMaven-2025.2-SNAPSHOT.jar` från `extension.2c8.com` med fäst SHA-256 `c9638f45…656f7f`; `agent-ci.yml` bygger nu pluginet och paketerar det med `--plugin-jar`. (Värden är blockerad från den här sessionens nätverk, men macOS-CI på `main` använder den.) |

Inte kontrollerbart härifrån (nätverket blockerar `ollama.com`; ingen Windows-maskin eller
MT-installation finns): vilka Ollama-taggar som finns, om `aws-lc-sys` bygger med MSVC utan NASM,
och var Modeling Tool lägger Extension Framework-JAR:en på Windows. Varje punkt har ett konkret
avgörande steg (avsnitt 9.3).

### 1.2 Funktionella brister per plattform (läst ur koden)

| Område | macOS arm64 | Windows x64 |
|---|---|---|
| Kompilerar | ja | **nej** (V1) |
| `jaine-agent web` | ja | **nej**: `HOME` krävs (`src/config.rs:282`) och `copilot::Config::for_web()` returnerar fel eftersom `verified_cli()` är `false` utanför macOS arm64 (`src/copilot.rs:214-217`), vilket stoppar hela webbläget |
| Öppna webbläsaren | `open` (`src/main.rs:2054`), avstängbart med `--no-browser`/`JAINE_NO_BROWSER` | saknas (`open` finns inte; flaggan fungerar) |
| Avsluta rent | SIGTERM/SIGHUP | bara Ctrl+C; stängt konsolfönster ger ingen städning (`src/main.rs:2091-2117`) → `agent.json` blir kvar, modelM8/Copilot dör okontrollerat |
| Andra webbagent nekas | ja (`settings_store::running_agent`, `libc::kill(pid, 0)` + port) | processkontrollen är `alive = true` (`src/settings_store.rs:182`); fungerar bara via portkontrollen, och `agent.json` skrivs ändå inte |
| Tray-app | ja (Tauri, macOS arm64) | **nej** (V10) |
| Privat lagring (sessioner, projekt, källor, artefakter, sparade chattar, 2c8-inställningar, `agent.json`, modellval) | ja | **nej**: alla funktioner är stubbar som returnerar fel (`src/session_disk.rs:504-531`, `src/projects.rs:2917-2999`) |
| Godkännandejournal | ja | **nej** (`src/journal.rs:111-114`) ⇒ varje godkännande blir `notRecorded` ⇒ **inga skrivningar till 2c8 är möjliga** |
| `setup` | ja | **nej** (`src/setup.rs:204`) |
| Copilot | ja | **nej** (ingen hash; dessutom returnerar `start_runtime` fel uttryckligen, `src/copilot.rs:1786-1787`) |
| modelM8 som STDIO | ja | **nej**: `env_clear()` + `PATH=/usr/bin:/bin` (`src/mcp.rs:830-835`) tar bort `SystemRoot` m.m.; startfilen är ett sh-skript; inget Windows-paket (V8) |
| Barnprocesser städas | processgrupp + SIGKILL (Copilot) / `kill_on_drop` (modelM8) | `TerminateProcess` bara på direkt barn ⇒ barnbarn blir kvar |
| Standardmodell Ollama | `gemma4:12b-mlx` | samma MLX-tagg, som bara finns på Apple |
| Distribution och release | `.tar.gz` + `Starta JAIne.command` + Copilot + plugin (CI-byggt); tray som `.app`/`.dmg` (inte i release) | finns inte |
| Plugin | ja, byggs i macOS-CI | koden ok; `agent.json` skrivs aldrig av agenten; `PluginConfigTest` kastar `UnsupportedOperationException` (POSIX-rättigheter); `fetch-ef.sh`/`build.sh` är bash |
| Radslut | – | **ingen `.gitattributes`**: med `core.autocrlf=true` får `jaine.properties` CRLF ⇒ `PluginConfigTest.packagedConfigurationContainsOnlyPublicDefaults` och `build_distribution.STOCK_CONFIG`-kontrollen fallerar; sh-skript och Python-shebangs förstörs |

---

## 2. Målbild

| Nivå | Plattform | Rust-target | Krav |
|---|---|---|---|
| 1 | macOS arm64 | `aarch64-apple-darwin` | Allt som idag, oförändrat beteende. |
| 1 | Windows x64 | `x86_64-pc-windows-msvc` (statisk CRT) | Full funktion: webbläge, Copilot, privat lagring, journal, skrivningar, `setup`, plugin i paketet, releasepaket `.zip`, tray-app i systemfältet med installerare (motsvarar `.dmg`). |
| 2 (valfritt, efter nivå 1) | macOS x64, Windows arm64 | `x86_64-apple-darwin`, `aarch64-pc-windows-msvc` | Kräver modelM8-paket för respektive mål (spår J). Copilot-binärer finns (V6). |

Princip: **samma säkerhetsgarantier på båda plattformarna**. Där Windows saknar en POSIX-mekanism
används närmaste motsvarighet (ACL i stället för `0600`, reparse-punkter i stället för symlänkar,
jobbobjekt i stället för processgrupper). Inget får "fail open".

---

## 3. Arkitekturbeslut

### 3.1 Ett plattformslager, `src/platform/`

All OS-specifik kod flyttas till en modul med fasta, plattformsneutrala signaturer. Övriga moduler
får **inte** använda `libc`, `std::os::unix`, `std::os::windows` eller `#[cfg(unix|windows)]` i
produktionskod efter avslutad plan (kontrolleras i CI, se L3).

```
src/platform/
  mod.rs              – deklarerar undermodulerna, inget annat
  private_fs/mod.rs   – API + gemensam dokumentation
  private_fs/unix.rs  – nuvarande kod från session_disk.rs, flyttad oförändrad
  private_fs/windows.rs
  process/mod.rs      – API
  process/unix.rs
  process/windows.rs
  trust/mod.rs        – verified_cli, trusted_directory, private_directory
  trust/unix.rs
  trust/windows.rs
  trust/pins.rs       – tabell: mål → (CLI-filnamn, SHA-256)
  layout.rs           – filnamn, startkommandon, home_dir, modelM8-mål
  shell/mod.rs        – open_browser, shutdown_signal
  shell/unix.rs
  shell/windows.rs
```

(`unix.rs` heter så eftersom koden är POSIX och därmed även kompilerar i det befintliga
Linux-jobbet; målet för den är macOS.)

#### API `platform::private_fs` (låses i fas 0)

```rust
pub fn create_parents(path: &Path) -> Result<(), String>;
pub fn private_dir(path: &Path) -> Result<(), String>;            // skapa eller verifiera
pub fn existing_private_dir(path: &Path) -> Result<bool, String>; // verifiera utan att skapa
pub fn open_private(path: &Path, create: bool) -> Result<File, String>;
pub fn create_new_private(path: &Path) -> Result<File, String>;   // O_EXCL-motsvarighet
pub fn open_private_append(path: &Path) -> Result<File, String>;
pub fn read_private(path: &Path, limit: u64) -> Option<Vec<u8>>;
pub fn private_exists(path: &Path) -> bool;
pub fn replace_private(path: &Path, bytes: &[u8]) -> Result<(), String>;
pub fn rename_replace(from: &Path, to: &Path) -> std::io::Result<()>;
pub fn sync_dir(path: &Path) -> std::io::Result<()>;
pub fn is_private_file(file: &File) -> bool;   // ägare, rättigheter/ACL, länkantal 1
pub fn is_private_dir(file: &File) -> bool;
pub fn link_count(file: &File) -> std::io::Result<u64>;
pub fn file_identity(file: &File) -> std::io::Result<(u64, u64)>; // (dev, ino) / (volym, filindex)
pub enum LockMode { Wait, TryOnce }
pub struct FileLock(File);                      // låser upp vid Drop
pub fn lock_exclusive(file: File, mode: LockMode) -> Result<FileLock, String>;
```

`lock_exclusive` implementeras med `std::fs::File::lock/try_lock` (V5) på båda plattformarna –
samma `flock`-semantik som idag på macOS.

#### API `platform::process`

```rust
pub enum EnvProfile<'a> {
    Modelm8,                                                // NODE_ENV=production + whitelist
    CopilotRuntime { dir: &'a Path },                       // isolerat hem/temp
    CopilotInteractive { home: &'a Path, state: &'a Path }, // inloggning/sparad inloggning
    Diagnostics,                                            // doctor --modelm8
}
pub fn apply_base_env(cmd: &mut tokio::process::Command, profile: EnvProfile<'_>);
pub struct ProcessTree { /* macOS: pgid, Windows: jobbhandtag */ }
impl ProcessTree {
    pub fn prepare(cmd: &mut tokio::process::Command); // mac: process_group(0); win: CREATE_NEW_PROCESS_GROUP|CREATE_NO_WINDOW
    pub fn attach(child: &tokio::process::Child) -> Result<Self, ()>;
    pub fn terminate(&mut self) -> Result<(), ()>;     // mac: kill(-pgid, SIGKILL); win: TerminateJobObject
}
pub fn init();                                         // win: lägg agenten i eget jobb; mac: no-op
pub fn is_alive(pid: u32) -> bool;                     // för tester och verifieringsskript
pub fn create_private_runtime_dir(path: &Path) -> std::io::Result<()>;
```

Basmiljö per OS (det som släpps igenom efter `env_clear()`):

| OS | Alltid | Copilot interaktiv dessutom |
|---|---|---|
| macOS | `PATH=/usr/bin:/bin` (login: `+:/usr/sbin:/sbin`, som idag) | `HOME`, `COPILOT_HOME` |
| Windows | `SystemRoot`, `windir`, `SystemDrive`, `ComSpec`, `PATHEXT`, `PATH=%SystemRoot%\System32;%SystemRoot%;%SystemRoot%\System32\Wbem`, `NUMBER_OF_PROCESSORS`, `PROCESSOR_ARCHITECTURE`, `TEMP`/`TMP` (privat katalog för runtime) | `USERPROFILE`, `HOMEDRIVE`, `HOMEPATH`, `APPDATA`, `LOCALAPPDATA`, `COPILOT_HOME` |

Utan `SystemRoot` startar inte Winsock (Node och Rust-nätverk på Windows); därför är den obligatorisk.

Windows processträd: `process::init()` lägger agenten i ett jobbobjekt med
`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` vid start (alla ättlingar ärver det atomärt, så inget dör kvar
om agenten kraschar). Varje modelM8-/Copilot-process får dessutom ett eget nästlat jobb direkt
efter `spawn`; `terminate()` dödar det jobbet. Barnbarn som hinner skapas innan tilldelningen
ligger fortfarande i agentens jobb och dör senast när agenten avslutas – dokumenteras.

#### API `platform::layout`

```rust
pub fn home_dir() -> Option<PathBuf>;              // mac: HOME, win: USERPROFILE (absolut krävs)
pub fn agent_binary_name() -> &'static str;        // "jaine-agent" / "jaine-agent.exe"
pub fn modelm8_launcher(root: &Path) -> PathBuf;   // mac: modelm8/bin/modelm8, win: modelm8\bin\modelm8.cmd
pub fn modelm8_node(root: &Path) -> PathBuf;       // runtime/node | runtime\node.exe
pub struct Launch { pub program: PathBuf, pub args: Vec<OsString>, pub env: Vec<(OsString, OsString)>, pub cwd: PathBuf }
pub fn modelm8_launch(command: &Path, bundled_root: Option<&Path>) -> Result<Launch, String>;
pub fn copilot_cli(root: &Path) -> PathBuf;        // copilot/bin/copilot | copilot\bin\copilot.exe
pub fn host_target() -> Option<&'static str>;      // "macos-arm64" | "windows-x64" | nivå 2 | (linux-x64 för befintlig CI)
```

`modelm8_launch` på Windows: för den medföljande modelM8 startas `runtime\node.exe
app\dist\index.js` direkt med `MODELM8_ENV=production` (ingen `cmd.exe`, ingen
"Terminate batch job (Y/N)?" vid Ctrl+C). För ett externt `MODELM8_COMMAND` tillåts `.exe`, och
`.cmd/.bat` startas utan argument (agenten skickar inga argument, så batch-argumentinjektion är inte
möjlig) i ett eget jobb.

#### API `platform::trust`

```rust
pub fn verified_cli(path: &Path) -> bool;           // hash mot pins.rs för host_target()
pub fn trusted_directory(path: &Path, private_leaf: bool) -> bool;
pub fn private_directory(path: &Path) -> bool;
```

#### API `platform::shell`

```rust
pub fn open_browser(url: &str) -> Result<(), String>; // mac: open, win: ShellExecuteW
pub async fn shutdown_signal(stop_on_hangup: bool, stop_on_stdin_close: bool);
```

Webbläsaren styrs av det som redan finns på `main`: `web --no-browser` och `JAINE_NO_BROWSER`
(`src/main.rs:1875-1881`). `open_browser` anropas bara när ingen av dem är satt. Testskripten byter
dagens trick med en `open`-stubb först i `PATH` (fungerar inte på Windows) mot `JAINE_NO_BROWSER=1`.

Windows-`shutdown_signal` lyssnar på `ctrl_c`, `ctrl_break`, `ctrl_close`, `ctrl_shutdown`,
`ctrl_logoff` (tokio har alla). `ctrl_break` används av testskripten för att stoppa agenten
(motsvarar SIGTERM).

**Ny flagga för övervakande appar: `web --no-browser --stop-on-stdin-close`.** Agenten avslutas
rent när stdin stängs. Skäl: tray-appen på Windows är en GUI-process utan konsol och kan inte skicka
SIGTERM eller Ctrl+Break till sitt barn. Med flaggan stoppar tray-appen agenten genom att stänga
dess stdin, och kraschar tray-appen stängs stdin av operativsystemet – agenten städar då själv
(`agent.json`, modelM8, Copilot) i stället för att bli föräldralös. Fungerar likadant på macOS, där
tray-appen kan gå över till samma mekanism och slippa `stop_orphan`/`/bin/ps`.

### 3.2 Säkerhetsmodell på Windows (motsvarighet till 0700/0600)

| macOS-regel idag | Windows-motsvarighet |
|---|---|
| ägare = `geteuid()` | ägar-SID = processens token-användare (`GetTokenInformation(TokenUser)`) |
| `mode & 0o077 == 0` + ingen utökad ACL | DACL innehåller endast tillåt-ACE:er för användaren, `SYSTEM` (S-1-5-18) och `Administrators` (S-1-5-32-544). Varje annan tillåt-ACE (Everyone, Users, Authenticated Users, …) ⇒ inte privat. Neka-ACE:er godtas. |
| skapa med `mode(0o700/0o600)` | skapa med `SECURITY_ATTRIBUTES` och skyddad DACL `D:P(A;OICI;FA;;;<användar-SID>)(A;OICI;FA;;;SY)` i samma anrop (`CreateDirectoryW`/`CreateFileW`) – ingen TOCTOU |
| `O_NOFOLLOW`, avvisa symlänk | öppna med `FILE_FLAG_OPEN_REPARSE_POINT` (+ `FILE_FLAG_BACKUP_SEMANTICS` för kataloger) och avvisa `FILE_ATTRIBUTE_REPARSE_POINT`; gäller symlänkar och junctions |
| `nlink == 1` | `GetFileInformationByHandle().nNumberOfLinks == 1` |
| `(dev, ino)` | `(dwVolumeSerialNumber, nFileIndexHigh<<32 \| nFileIndexLow)` |
| `flock` | `File::lock/try_lock` (V5) |
| atomär ersättning `rename` + dir-fsync | `FlushFileBuffers` + `std::fs::rename` (ersätter befintlig fil); `sync_dir` öppnar katalogen med `FILE_FLAG_BACKUP_SEMANTICS` och gör `FlushFileBuffers`; `ERROR_ACCESS_DENIED` behandlas som "stöds inte" och returnerar `Ok` (NTFS journalför metadata) – dokumenteras som skillnad |
| fildelning | alla öppningar med `FILE_SHARE_READ \| FILE_SHARE_WRITE \| FILE_SHARE_DELETE`, så att borttagning/ersättning av t.ex. `agent.json` och sparade chattar fungerar medan filen är öppen |
| långa sökvägar | egna `CreateFileW`/`CreateDirectoryW`-anrop får `\\?\`-prefix; `workspace-history\<uuid>\<128 hex>.json\<uuid>.json` under `%LOCALAPPDATA%\JAIne\Data` kan passera 260 tecken |
| betrodd katalog för Copilot-CLI | ägare ∈ {användaren, Administrators, SYSTEM, TrustedInstaller} och ingen skriv-/ändra-ACE för andra än dessa längs hela sökvägen. `%LOCALAPPDATA%\Programs\JAIne` och `C:\Program Files\JAIne` godkänns; `C:\JAIne` (ärver "Authenticated Users: Modify") underkänns – samma tanke som `/Applications` och `/tmp` på macOS idag. |

### 3.3 Distributionslayout

```
jaine-<os>-<arch>/
  README.md                        (DISTRIBUTION.md)
  modelm8.lock.json
  bin/jaine-agent[.exe]
  bin/.env.example
  modelm8/{bin/modelm8[.cmd], runtime/node[.exe], app/…, manifest.json, LICENSE}
  copilot/bin/copilot[.exe], copilot/LICENSE.md
  plugin/jaine.jar(.sha256)        (byggs i CI mot fetch-ef-JAR:en, som på macOS sedan #129)
  macOS:   Starta JAIne.command
  Windows: Starta JAIne.cmd
```

Arkiv: `.tar.gz` för macOS, `.zip` för Windows (skapas med Python `zipfile`, inte `tar`).
Rekommenderad installationsplats: macOS `~/Applications`, Windows `%LOCALAPPDATA%\Programs\JAIne`.

Tray-appen buntar samma distribution som resurs (`Resources/jaine` på macOS, `jaine\` i
installationskatalogen på Windows). På Windows byggs en NSIS-installerare med
`installMode: currentUser`. **[verifierat i Tauris `installer.nsi`]** Per-användarinstallationen
hamnar i `$LOCALAPPDATA\${PRODUCTNAME}` = `%LOCALAPPDATA%\JAIne` – exakt den katalog som
`paths.rs` i dag använder som agentens datakatalog på Windows. Avinstallationen tar bara bort
installerade filer och en tom katalog, så data försvinner inte, men installation och privata data
skulle blandas i samma katalog (och NSIS skapar katalogen med ärvd ACL, inte den privata DACL:en).

**Beslut:** agentens datakatalog på Windows blir `%LOCALAPPDATA%\JAIne\Data` (samma form som
macOS `~/Library/Application Support/JAIne/Data`); konfigurationen ligger kvar i
`%APPDATA%\JAIne`. Ingen migrering behövs, eftersom agenten aldrig har kunnat spara något på
Windows. Ändringen görs i `paths.rs` (G), `JaineConfig.agentFile()` (K) och tray-appens
`data_dir()` (T1), och måste vara mergad före första Windows-release.

Installationskatalogen `%LOCALAPPDATA%\JAIne` är användarägd och godkänns av `trusted_directory`
(3.2), så kopieringen till en privat runtime-katalog som macOS behöver (för att `/Applications` är
skrivbar för admin-gruppen) behövs inte på Windows; agenten körs direkt från
`%LOCALAPPDATA%\JAIne\jaine\bin\jaine-agent.exe`.

### 3.4 Windows-bygget

- Target `x86_64-pc-windows-msvc`, `-C target-feature=+crt-static` i `agent-rs/.cargo/config.toml`
  (ingen VC++-redistributable behövs hos användaren).
- `aws-lc-sys` (V4): CI-jobbet installerar NASM (`choco install nasm`), CMake finns på
  `windows-2025`-runnern; alternativt `AWS_LC_SYS_PREBUILT_NASM=1`. Fas 0 avgör vilket som krävs
  genom att jobbet går grönt.

### 3.5 Release och automatiska uppdateringar

**Beslut (från uppdragsgivaren):** tray-paketen publiceras **osignerade** (ingen Apple-notarisering,
ingen Authenticode). Windows- och macOS-byggena signeras med en **Tauri-uppdateringsnyckel** och
tray-appen **uppdaterar sig automatiskt på båda OS**. Förebild: `janolss/rawlabelprint` (läst på `5e98d3b`:
`.github/workflows/release.yml`, `ci.yml`, `src-tauri/tauri.conf.json`, `tauri.updater.conf.json`,
`src/update_check.rs`, `scripts/sync-version.mjs`, README).

#### Jämförelse

| Punkt | rawlabelprint | JAIne i dag (`b864220`) | JAIne enligt planen |
|---|---|---|---|
| Utlösare | tagg `v*` | tagg `v*` | samma |
| Versionskontroll | `sync-version.mjs` håller `package.json`, `tauri.conf.json`, `Cargo.toml` och `Cargo.lock` lika; CI kör `--check`; taggen kontrolleras inte mot versionen | `verify-tag` kräver tagg = `agent-rs/Cargo.toml`; tray-versionen (0.5.0 på fyra ställen) kontrolleras inte | `scripts/sync_version.py` för agent och tray tillsammans; `verify-tag` och CI kör `--check` (I4, T15) |
| Vad releasen innehåller | `.deb`, AppImage, NSIS-`.exe` och `latest.json`; **ingen macOS** | bara `jaine-agent-<v>-macos-arm64.tar.gz` + `.sha256`; tray-appen publiceras inte | agentarkiv för macOS och Windows, `JAIne_<v>_aarch64.dmg` (förstainstallation), `JAIne_<v>_aarch64.app.tar.gz` (uppdatering), `JAIne_<v>_x64-setup.exe` (installation och uppdatering) och `latest.json`, allt med `.sha256` |
| Hur paketen byggs | varje release-jobb bygger från källkod | release återanvänder `agent-ci.yml`, som bygger och testar distributionen | tray-jobben **laddar ned den testade distributionen** från `agent-ci`/`agent-windows-ci` och buntar den, så att releasen innehåller exakt den agent som testerna körde mot |
| Kodsignering | ingen; README beskriver SmartScreen och högerklick→Öppna på macOS | ingen; DISTRIBUTION.md beskriver `xattr` | ingen Developer ID/Authenticode (beslut); macOS-bunten ad hoc-signeras (`signingIdentity: "-"`, se 3.5 punkt 6); SmartScreen-texten och `xattr`/Systeminställningar för förstainstallationen dokumenteras (T9, Z) |
| Uppdateringsnyckel | `TAURI_SIGNING_PRIVATE_KEY`(+`_PASSWORD`) som repo-secrets, används bara i Windows- och AppImage-jobben; `createUpdaterArtifacts` bara via `tauri.updater.conf.json`, så CI-byggen är osignerade | finns inte | samma mönster, men **egen nyckel för JAIne** (inte rawlabelprints), och secrets i GitHub-miljön `release` så att bara release-arbetsflödet kommer åt dem; används i både macOS- och Windows-jobbet |
| Uppdateringsmanifest | `jq` i publiceringsjobbet; `pub_date` = nu; `.sig` tas bort efter att ha bäddats in | – | Python i `publish_release.py`; plattformarna `windows-x86_64` och `darwin-aarch64`; `pub_date` = taggens commit-tid, eftersom JAIne:s publicering kräver att en omkörning ger samma bytes; `.sig` publiceras inte |
| Publicering | `softprops/action-gh-release` laddar upp allt i ett steg | `publish_release.py` via `gh`: skapar releasen, lägger bara till saknade filer, kräver samma SHA-256 som redan uppladdade filer | `publish_release.py` behålls (det är striktare) och utökas med fler filer |
| Kontroll i appen | GitHub API `releases/latest` var 6:e timme (första efter 30 s), utan autentisering; notis och menyrad; URL-vitlista | – | ingen GitHub API-kontroll: eftersom båda målen finns i `latest.json` räcker `updater().check()` på båda OS (färre anrop, ingen TLS i `ureq`); samma tider, notis och menyrad; av/på-ruta i inställningarna (T12, T14) |
| Automatisk installation | Windows: `tauri-plugin-updater` hämtar, verifierar signaturen och installerar när användaren väljer "Restart to update" (`installMode: passive`); Linux AppImage likadant; macOS: bara notis | – | Windows som rawlabelprint; **macOS också** (Tauri byter ut `.app`-bunten och startar om); på båda OS **stoppas agenten före installationen** (T13) |
| NSIS | `currentUser`, `downloadBootstrapper`, svenska och engelska | ingen Windows-bunt | samma; installationskatalogen krävde beslutet om datakatalog i 3.3 |
| Övrigt i CI | `cargo audit` på `Cargo.lock` | inget | `cargo audit` för `agent-rs/Cargo.lock` och `tray/src-tauri/Cargo.lock` (L, T8); rekommenderas, inte ett krav för att planen ska fungera |

#### Skillnader som JAIne måste hantera men rawlabelprint inte har
1. **Paketets storlek.** Installeraren och `.app.tar.gz` innehåller agent, modelM8 med Node och
   Copilot CLI (`copilot.exe` är ensam 205 MB, V7; macOS-binären är av samma storleksordning). rawlabelprints mönster håller den nedladdade installeraren i
   minnet (`Vec<u8>`) tills användaren startar om. Det fungerar, men innebär flera hundra MB minne
   under väntetiden. Storleken mäts i T8, och kravet är högst 500 MB. Blir den större används
   `download_and_install` direkt när användaren väljer att uppdatera, i stället för att hålla
   installeraren i minnet.
2. **Barnprocesser låser filer.** Se T13.
3. **Allt uppdateras tillsammans.** Agent, modelM8-paket och Copilot-hash följer med i samma
   installerare, så kompatibilitetskontrollen (`compatibility.rs`, exakt JAIne-version i
   modelM8-manifestet) blir aldrig inkonsekvent efter en uppdatering. Nedgradering stöds inte
   (sessionslagringen kan inte läsas av äldre agenter, `docs/storage.md`). Uppdateraren erbjuder
   bara nyare versioner; för att backa en trasig release publiceras en ny, högre version.
4. **Nyckeln.** Den skapas en gång med `npm run tauri signer generate -- -w <fil>`. Den publika delen
   checkas in i `tauri.conf.json`; den privata nyckeln och lösenordet läggs i miljön `release` och
   säkerhetskopieras offline. Förloras nyckeln kan installerade versioner inte uppdatera sig själva,
   och användarna måste installera nästa version manuellt. Läcker den kan någon som också kan
   publicera releaser i repot distribuera godtyckliga uppdateringar, och nyckeln måste då bytas i
   en version som installeras manuellt.
5. **Osignerat på Windows.** SmartScreen varnar vid första installationen, för att den nedladdade
   filen har Mark-of-the-Web. Installerare som tray-appen själv hämtar har ingen sådan markering och
   körs passivt utan varning. Det är Tauri-signaturen som skyddar mot manipulerade uppdateringar.
6. **Osignerat på macOS.** Förstainstallationen från `.dmg` kräver *Öppna ändå* i Systeminställningar
   eller `xattr -dr com.apple.quarantine`, som i dag. Uppdateringar som tray-appen själv hämtar får
   ingen karantänmarkering och startar utan Gatekeeper-fråga. På Apple silicon måste all kod vara
   minst ad hoc-signerad för att köras; därför sätts `bundle.macOS.signingIdentity` till `"-"` (ad
   hoc, ingen Apple-identitet) så att hela bunten får en giltig ad hoc-signatur och inte bara de
   binärer som länkaren råkar signera. CI kontrollerar med `codesign --verify --deep --strict` på
   den byggda `.app`. Detta ändrar inte beslutet om osignerade paket: ingen Developer ID och ingen
   notarisering.
7. **Skrivrätt till appens plats på macOS.** Tauri ersätter bunten där den ligger, oftast
   `/Applications/JAIne.app`. Administratörskonton får skriva där; ett standardkonto får det inte.
   Misslyckas installationen visar tray-appen felet och en länk till release-sidan i stället för
   att försöka igen; manuell installation från `.dmg` fungerar alltid. (Avsnitt 10, rad 21.)
8. **Agentkopian på macOS.** Tray-appen kör agenten från en kopia per version i
   `~/Library/Application Support/JAIne/runtime/<version>` (`tray/src-tauri/src/runtime.rs`). Efter en
   uppdatering kopierar den nya versionen sin agent dit och tar bort den gamla kopian, som redan i
   dag. Ingen ändring behövs, men det är skälet till att den gamla agenten måste vara stoppad innan
   den nya versionen startar (annars vägrar den nya agenten, eftersom `agent.json` pekar på en levande
   process).

---

## 4. Så görs arbetet parallellt utan merge-konflikter

1. **Fas 0 gör alla sömmar först.** Nya moduler, signaturer, `Cargo.toml`, `Cargo.lock`,
   `main.rs`-modullistor, Windows-CI-filen, `.gitattributes` och plattformstabellen i Python skapas
   i *en* PR. Efter den ändrar inget spår delade filer.
2. **En fil = ett spår.** Ägarmatrisen (avsnitt 7) är bindande. Behöver ett spår ändra en fil som
   ägs av ett annat, beställs ändringen som en liten separat PR som mergas före – aldrig inbakad.
3. **Tester flyttas ut ur produktionsfilerna i fas 0.** Varje `mod tests` i filer som flera spår rör
   flyttas till en syskonfil med `#[path = "…_tests.rs"]` (mönstret finns redan för
   `copilot_tests.rs`). Då äger produktionsspåret `x.rs` och testspåret `x_tests.rs`.
4. **`Cargo.toml`/`Cargo.lock` ändras bara i fas 0.** Alla `windows-sys`-features deklareras där.
   Ny feature senare = egen mikro-PR som mergas först.
5. **Tester som ännu inte kan gå på Windows** markeras i fas 0 med
   `#[cfg_attr(windows, ignore = "W-<spår>: <orsak>")]`. Spåret som äger filen tar bort sin egen
   markering. `grep -rn 'ignore = "W-'` i CI visar vad som återstår.
6. **Plattformstabeller skrivs kompletta i fas 0** (alla rader, nivå 1 och 2, med `None` = "inte
   verifierat, vägra"). Spår ändrar bara värden i sina egna rader – rad-disjunkta diffar.
7. **Dokumentation skrivs i fas Z.** Varje spår-PR har en sektion "Underlag för dokumentation".
   Ingen spår-PR rör `README.md`, `DISTRIBUTION.md` eller `agent-rs/docs/*`.
8. **CI-filer ägs av spår L** (utom skelettet från fas 0 och release-filen, som ägs av I4).
9. **Ingen omformatering av filer man inte äger.** `cargo fmt --check` i CI.
10. **Beteendet på macOS får inte ändras** utan att det står i PR:en. macOS-CI (`agent-ci.yml`)
    och det befintliga Linux-jobbet måste vara gröna på varje PR.

---

## 5. Fas 0 – grund (ett PR, seriellt, blockerar allt annat)

Ägare: en person. Uppskattning: 2–3 dagar.

### 5.1 Repo-nivå
1. Skapa `.gitattributes`:
   ```
   * text=auto eol=lf
   *.cmd text eol=crlf
   *.bat text eol=crlf
   *.ps1 text eol=crlf
   *.png binary
   *.ico binary
   *.icns binary
   *.jar binary
   *.zip binary
   *.gz binary
   *.dmg binary
   *.exe binary
   ```
   Kör `git add --renormalize .` och verifiera att diffen är tom (alla filer är LF idag).

### 5.2 Rust-beroenden och byggkonfig (`agent-rs/Cargo.toml`, `Cargo.lock`, `.cargo/config.toml`)
2. Flytta `libc` till `[target.'cfg(unix)'.dependencies]`.
3. Lägg till:
   ```toml
   [target.'cfg(windows)'.dependencies]
   windows-sys = { version = "0.61", features = [
     "Win32_Foundation", "Win32_Security", "Win32_Security_Authorization",
     "Win32_Storage_FileSystem", "Win32_System_JobObjects", "Win32_System_Threading",
     "Win32_System_Console", "Win32_UI_Shell", "Win32_System_Memory",
     "Win32_System_SystemServices" ] }
   ```
4. Registrera två testhjälpare som exempel (byggs av `cargo test`, ingår aldrig i distributionen):
   ```toml
   [[example]]
   name = "mock-mcp"
   path = "tests/support/mock_mcp.rs"
   [[example]]
   name = "mock-copilot"
   path = "tests/support/mock_copilot.rs"
   ```
   Filerna skapas med en `fn main() {}` som spår H fyller.
5. `agent-rs/.cargo/config.toml`: `[target.x86_64-pc-windows-msvc] rustflags = ["-C", "target-feature=+crt-static"]`.
6. Kör bara `cargo build` (inte `generate-lockfile`) så att endast nya poster tillkommer i låsfilen. Granska diffen.

### 5.3 Plattformslagret (`src/platform/**`)
7. Skapa alla filer i 3.1 med API:erna exakt som ovan.
8. **macOS-implementationer = befintlig kod, flyttad oförändrad:**
   - `session_disk.rs::platform::{no_extended_acl, no_acl_grants, private, private_dir, create_parents, open_private, read_private, private_exists, replace_private, open_private_append, open_checked}` → `private_fs/unix.rs`.
   - `copilot.rs::{verified_cli, trusted_directory, private_directory}` → `trust/unix.rs`; hashen → `trust/pins.rs`.
   - `copilot.rs::RuntimeGroup::terminate` (utan testobservatören) → `process/unix.rs` som `ProcessTree`.
   - `main.rs::shutdown_signal` → `shell/unix.rs`; `Command::new("open")` → `shell/unix.rs::open_browser`.
   - `paths::{distribution_root, modelm8_launcher}` blir tunna vidarebefordringar till `layout.rs`.
9. **Windows-implementationer = stubbar som kompilerar och vägrar** (returnerar
   `Err("not supported on this platform yet")`, `false`, eller gör ingenting för `sync_dir`).
   Undantag som implementeras fullt redan i fas 0 eftersom de är små och behövs av flera spår:
   `layout::home_dir()` (USERPROFILE), `layout::agent_binary_name()`, `layout::copilot_cli()`,
   `layout::modelm8_node()`, `layout::host_target()`, `process::is_alive()` (OpenProcess +
   GetExitCodeProcess), `lock_exclusive` (std), `shell::shutdown_signal` (tokio windows-signaler),
   `shell::open_browser` (ShellExecuteW).
10. `session_disk.rs` behåller sina publika namn som `pub(crate) use crate::platform::private_fs::*`
    så att `settings_store`, `saved_chats`, `simple_web`, `config`, `journal`, `projects`, `copilot`
    kompilerar oförändrade. Ta bort de gamla `#[cfg(not(unix))]`-stubbarna i `session_disk.rs` –
    nu kommer stubbarna från plattformslagret ⇒ V1 löst.
11. `main.rs`: lägg till `mod platform;`, anropa `platform::process::init()` först i `main`,
    `platform::shell::open_browser` (rad 2054, fortfarande villkorad av `open_browser`) och
    `platform::shell::shutdown_signal`. Ersätt `"idempotencyKey": cfg!(unix)` (rad 171) med
    `projects::idempotency_supported()` (funktion i `projects.rs` som returnerar `cfg!(unix)` tills
    B3 ändrar den). Utöka argumenttolkningen (rad 1875-1881) med `--stop-on-stdin-close` (bara
    tillsammans med `web`, i valfri ordning med `--no-browser`; usage-texterna och testet i
    `tests/doctor.rs:780-786` uppdateras i samma PR) och skicka flaggan till
    `shutdown_signal(stop_on_hangup, stop_on_stdin_close)` – signaturen i 3.1 utökas med den
    parametern. Inget annat spår rör `main.rs`.
11b. `settings_store::running_agent`: ersätt `#[cfg(unix)] libc::kill(pid, 0)` / `#[cfg(not(unix))]
    alive = true` (rad 176-186) med `platform::process::is_alive(pid)`, så att Windows-kontrollen
    blir riktig när agenten väl skriver `agent.json` där.
12. `copilot.rs`: ersätt de flyttade funktionerna med `use crate::platform::trust::*` och
    `ProcessTree` (beteende oförändrat). Ta bort den oåtkomliga `#[cfg(not(unix))] return Err` och
    gör katalogskapandet till `platform::process::create_private_runtime_dir` (V3 löst; på Windows
    returnerar stubben fel tills spår A/C2 är klara).

### 5.4 Testfiler flyttas ut (ren flytt, ingen logikändring)
13. Med `#[cfg(test)] #[path = "<namn>_tests.rs"] mod tests;`:
    `mcp.rs → mcp_tests.rs`, `projects.rs` (`disk::tests` → `projects_disk_tests.rs`),
    `sessions.rs` (`persistence_tests` → `sessions_persistence_tests.rs`), `session_disk.rs`
    (testerna → `platform/private_fs/unix_tests.rs`), `journal.rs → journal_tests.rs`,
    `config.rs → config_tests.rs`, `settings_store.rs → settings_store_tests.rs`,
    `saved_chats.rs → saved_chats_tests.rs`, `simple_web.rs → simple_web_tests.rs`,
    `setup.rs → setup_tests.rs`, `compatibility.rs → compatibility_tests.rs`.
14. Fixa V2: flytta `wait_for_state` ut ur `#[cfg(unix)]` (den är plattformsneutral).

### 5.5 Python-plattformstabell
15. Ny `agent-rs/scripts/platforms.py`, enda källan för:
    ```python
    TARGETS = {
      "macos-arm64":   {"tier": 1, "host": ("Darwin", "arm64"), "rust": "aarch64-apple-darwin",  "exe": "",     "archive": "tar.gz",
                        "copilot_asset": "copilot-darwin-arm64.tar.gz", "copilot_member": "copilot",
                        "copilot_archive_sha256": "081e8b48ef046c7a1d1c1f3178fa0260998c2848fa720b600a27f24840e4f8bc",
                        "copilot_cli_sha256": "154302a5260fa6970b9ff5e887bf3fbc37b42363ac2ba8a9b8ecd99ed261a13a",
                        "start_file": "Starta JAIne.command"},
      "windows-x64":   {"tier": 1, "host": ("Windows", "AMD64"), "rust": "x86_64-pc-windows-msvc", "exe": ".exe", "archive": "zip",
                        "copilot_asset": "copilot-win32-x64.zip", "copilot_member": "copilot.exe",
                        "copilot_archive_sha256": None, "copilot_cli_sha256": None,
                        "start_file": "Starta JAIne.cmd"},
      "macos-x64":     {"tier": 2, ... alla hashar None},
      "windows-arm64": {"tier": 2, ... alla hashar None},
      # Endast för det befintliga Linux-CI-jobbet; inget Copilot, ingen startfil, ingen release.
      "linux-x64":     {"tier": None, "host": ("Linux", "x86_64"), "rust": "x86_64-unknown-linux-gnu", "exe": "", "archive": "tar.gz",
                        "copilot_asset": None, "copilot_member": None, "copilot_archive_sha256": None,
                        "copilot_cli_sha256": None, "start_file": None},
    }
    ```
    `None` = vägra. Spår D fyller i Windows-hasharna (V7) efter egen nedladdningskontroll.

### 5.6 CI-skelett
16. Ny `.github/workflows/agent-windows-ci.yml` (`windows-2025`, `workflow_call` + push/PR mot
    `main`): checkout, rustup 1.98.1 + clippy, NASM, `node --test web/app.test.cjs
    web/simple.test.cjs`, `python -m unittest` för de portabla skripttesterna, `cargo build
    --locked`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked`, och
    pluginet som i macOS-jobbet: `actions/setup-java` (temurin 21) och
    `bash plugin/scripts/fetch-ef.sh` + `bash plugin/scripts/build.sh` (Git Bash finns på
    Windows-runnern; `fetch-ef.sh` faller tillbaka på `sha256sum`, som Git Bash har).
17. Kör Windows-jobbet, markera varje test som faller med `#[cfg_attr(windows, ignore = "W-<spår>: …")]`
    enligt ägarmatrisen. **Fas 0 är klar när macOS-, Linux- och Windows-jobben är gröna.**

### 5.7 Kontrakt som fas 0 dokumenterar i `src/platform/mod.rs`
18. Kort beskrivning per funktion av vad "privat", "betrodd" och "atomär" betyder per OS (texten i
    3.2). Det är specifikationen spår A, C3 och D implementerar mot.

---

## 6. Spår efter fas 0

Varje spår: **äger** (får ändra), **steg**, **tester**, **klart när**, **beror på**.

### Spår A – Privat lagring på Windows (`platform/private_fs/windows.rs`)
Äger: `src/platform/private_fs/windows.rs`, `src/platform/private_fs/windows_tests.rs` (ny).
Steg:
- A1 Token-SID: hämta användarens SID en gång (`OpenProcessToken`, `GetTokenInformation(TokenUser)`), cacha i `OnceLock`.
- A2 Skapande: `create_parents`, `private_dir`, `create_new_private`, `open_private(create=true)` via `CreateDirectoryW`/`CreateFileW` med säkerhetsbeskrivare från SDDL (`ConvertStringSecurityDescriptorToSecurityDescriptorW`), `\\?\`-prefix för absoluta vägar, delningsflaggor enligt 3.2, `FILE_FLAG_OPEN_REPARSE_POINT`.
- A3 Verifiering: `is_private_file/is_private_dir` via `GetSecurityInfo(handle, SE_FILE_OBJECT, OWNER|DACL)`; gå igenom ACE:er (`GetAce`), avvisa reparse-punkter, kräv `nNumberOfLinks == 1` för filer. `create_parents` kontrollerar varje komponent (ingen reparse-punkt, är katalog) likt macOS-versionen och tillåter `Prefix`-komponenten (macOS-versionen avvisar allt utom `RootDir|Normal`).
- A4 `replace_private`, `rename_replace`, `sync_dir`, `link_count`, `file_identity`, `read_private`, `private_exists`, `open_private_append` (`FILE_APPEND_DATA`).
- A5 Felmeddelanden identiska med macOS-varianten (testerna jämför text på flera ställen).
Tester (`windows_tests.rs`, `#[cfg(windows)]`): skapa → ACL har bara användare+SYSTEM; lägg till
`Everyone:R` med `icacls` → avvisas; junction (`mklink /J`) och symlänk (om rättighet finns, annars
hoppa) → avvisas; hårdlänk → `link_count == 2` avvisas; `replace_private` medan läsare har filen
öppen; `try_lock` i två processer (barnprocess via `current_exe`); väg > 260 tecken.
Klart när: `cargo test platform::private_fs` grönt i Windows-CI; macOS-tester oförändrat gröna.
Beror på: fas 0.

### Spår B – Lagringsanvändarna går via plattformslagret (macOS-verifierat, Windows följer av A)
Fyra oberoende delspår; var och en tar bort all `libc`/`std::os::unix` ur sin fil och sina
`W-B*`-markeringar när A är mergat.

- **B1 `session_disk.rs` + `sessions_persistence_tests.rs`**: `Disk::open_with` använder `lock_exclusive(…, TryOnce)`, `create_new_private`, `rename_replace`, `sync_dir`; städning av `.<uuid>.new` via `is_private_file`. Testerna: dela upp i plattformsneutrala (persistens, omstart, lås, korrupt data) som körs överallt och `#[cfg(unix)]`-delar (läge `0o644`, `chmod +a`, `fork/execl`). Lägg `#[cfg(windows)]`-motsvarighet för "osäker fil avvisas" med `icacls`. Ersätt `fork`+`execl("/usr/bin/true")`-testet (CLOEXEC/flock-arv) med en plattformsneutral variant via `Command::new(current_exe())`.
- **B2 `journal.rs` + `journal_tests.rs`** (samt testet `decisions_and_outcomes_are_written_down` i `approvals.rs`, rad 1517): ta bort `#[cfg(unix)]`/`#[cfg(not(unix))] write_line`; en implementation med `create_parents`, `private_dir`, `open_private_append`, `lock_exclusive(Wait)`, `sync_dir`. Testerna körs på båda OS; rättighetsdelen delas som i B1. **Detta låser upp skrivningar till 2c8 på Windows.**
- **B3 `projects.rs` (disk-modulen + `idempotency_supported()`) + `projects_disk_tests.rs`**: ta bort `#[cfg(unix)] mod disk` / `#[cfg(not(unix))] mod disk`; en implementation. Ersätt `libc::flock` → `lock_exclusive(Wait)`, `custom_flags(O_NOFOLLOW…)` → `open_private`/`create_new_private`, `uid/mode/nlink`-kontroller i `recovery_file` → `is_private_file` + `link_count ∈ 1..=2` + `file_identity`, `File::open(dir).sync_all()` → `sync_dir`, `libc::_exit(79)` i krasch-krokar → `std::process::exit(79)`. `fs::hard_link`-publiceringen fungerar på NTFS. `idempotency_supported()` returnerar `true`.
- **B4 `settings_store.rs`, `saved_chats.rs`, `simple_web.rs` + deras `_tests.rs`**: inga funktionsändringar behövs efter fas 0 (de använder redan API:et; det gäller även `web-last-choice.json` från #129, `simple_web.rs:23`) – B4 gör testerna plattformsneutrala, inklusive `a_running_agent_is_found_only_while_its_process_and_port_are_alive`, som använder `std::os::unix::process::parent_id()` (byt till en barnprocess via `current_exe` vars pid skrivs i filen), och de fyra `#[cfg(unix)]`-testerna i `simple_web.rs` (rad 1070, 1149, 1319, 1639): `#[cfg(all(test, unix))]` → `#[cfg(test)]`, rättighetsassertioner via `platform::private_fs::is_private_file` i stället för `mode() & 0o077`; testet som gör katalogen `0o500` för att framkalla raderingsfel får en Windows-variant (neka-ACE `DE` via `icacls`).
Klart när: inga `libc`, `std::os::unix` eller `#[cfg(unix)]` i produktionskoden i B-filerna;
alla B-tester gröna på båda OS.
Beror på: fas 0 (macOS-delen), A (för att ta bort `W-B*`-markeringar).

### Spår C – Processer
- **C3 `platform/process/windows.rs`** (äger den filen + `process/windows_tests.rs`): `init()` (agentens eget jobb), `ProcessTree` med nästlat jobb, `apply_base_env` enligt tabellen i 3.1, `create_private_runtime_dir` (via A:s `private_dir`). Tester: barn som startar barnbarn (via `current_exe` i testläge), `terminate()` → båda borta (`is_alive`).
- **C1 `mcp.rs`, `doctor_modelm8.rs`** (äger dem + `mcp_tests.rs`): `prepare_modelm8_command` och `doctor_modelm8::check` använder `layout::modelm8_launch` + `apply_base_env(Modelm8|Diagnostics)` + `ProcessTree::prepare/attach`; `close()` och fel-vägar anropar `terminate()` före `child.wait()`. `mcp_tests.rs`: ersätt `/bin/sh`-mocken med exemplet `mock-mcp` från spår H, ersätt `/bin/kill -TERM` med en "dö"-fil som mocken bevakar eller `ProcessTree::terminate`, ta bort `#[cfg(unix)]` på de 20+ processtesterna. De ignorerade paketeringstesterna (`packaged_*`) får sin `#[cfg(unix)]`-kill-del ersatt likadant.
- **C2 `copilot.rs`** (äger den + `copilot_tests.rs` + `tests/fixtures/copilot_host_loop_probe.rs`): använd `apply_base_env(CopilotRuntime | CopilotInteractive)` i `browser_login`, `browser_info` och `start_runtime`; `ProcessTree` i stället för `RuntimeGroup` (testobservatören blir en wrapper i `copilot.rs`); `RuntimeDirectory::cleanup` gör upp till 10 försök med 100 ms paus på Windows (antivirus kan hålla filer). `copilot_tests.rs` byter från `#[cfg(all(test, unix))]` till `#[cfg(test)]`, CLI-fixturen blir exemplet `mock-copilot` (H), `libc::kill(pid, 0)` → `process::is_alive`, `libc::getpgid`-assertioner flyttas till `#[cfg(unix)]`-delar och får `#[cfg(windows)]`-motsvarighet (barnbarn dödas när runtime stängs). `chmod +a`-testet förblir macOS.
Klart när: modelM8-mock och Copilot-mock startas, används, kraschar, startas om och städas på båda
OS; inga kvarlämnade processer efter `cargo test` (CI-steg: lista processer med namnet
`mock-mcp`/`mock-copilot` efteråt, ska vara tom).
Beror på: fas 0; C1 och C2 dessutom H (mockarna), C3 (Windows), G (Windows-start av modelM8).

### Spår D – Copilot-förtroende
Äger: `src/platform/trust/**`, `agent-rs/scripts/fetch_copilot.py`, `scripts/test_fetch_copilot.py`,
Copilot-fälten i `scripts/platforms.py`.
Steg:
- D1 `pins.rs`: tabell `host_target() → (filnamn, cli_sha256)`. macOS arm64 (befintlig) och Windows x64 (V7). Nivå 2 lämnas `None`.
- D2 `trust/windows.rs`: `trusted_directory` enligt 3.2 (ägar-SID-lista, ingen skriv-ACE för andra, inga reparse-punkter längs vägen); `private_directory` via A:s `is_private_dir`; `verified_cli` öppnar filen med delningsläge som förhindrar skrivning (`FILE_SHARE_READ` utan `FILE_SHARE_WRITE`) medan hashen räknas och kräver `nNumberOfLinks == 1`.
- D3 `fetch_copilot.py`: tar `--target`, läser asset/hash ur `platforms.py`, packar upp `.tar.gz` med `tarfile` och `.zip` med `zipfile`, kräver exakt en medlem (`copilot` resp. `copilot.exe`), skriver `copilot/bin/<namn>`; `chmod` bara på macOS.
- D4 Verifiera hasharna själv: ladda ned, jämför arkiv- och binärhash, och för in dem i `platforms.py` och `pins.rs` i samma commit. `test_fetch_copilot.py` kontrollerar att `pins.rs` och `platforms.py` har samma värden genom att läsa `pins.rs` som text.
Klart när: `verified_cli` sann för den riktiga binären på respektive OS i CI (CI laddar ned och
verifierar), falsk för en ändrad byte; `trusted_directory` godkänner `%LOCALAPPDATA%\Programs\…` och
underkänner en katalog med `Users:(M)`.
Beror på: fas 0; D2 dessutom A.

### Spår E – Webbläge, uppstart och standardvärden
Äger: `src/platform/shell/**`, `src/config.rs`, `config_tests.rs`, `agent-rs/.env.example`.
Steg:
- E1 `config::simple_web()`: hemkatalog via `layout::home_dir()` (inte `HOME`); Copilot via `layout::copilot_cli(root)`.
- E2 Webbläget startar även när Copilot inte kan verifieras: `copilot = None`, logga en varning och visa i `/v1/settings` att Copilot inte är tillgänglig (simple.js hanterar redan en provider som inte är `enabled`). Varningstexten är OS-specifik (`~/Applications` resp. `%LOCALAPPDATA%\Programs`).
- E3 Standardmodell för Ollama: `gemma4:12b-mlx` på macOS arm64; på Windows en icke-MLX-tagg. Avgörs med kontrollsteget i 9.3 innan värdet sätts.
- E4 `shell/windows.rs`: `ShellExecuteW(…, "open", url, …, SW_SHOWNORMAL)` (anropas bara utan `--no-browser`/`JAINE_NO_BROWSER`).
- E6 `--stop-on-stdin-close` i `shell/unix.rs` och `shell/windows.rs`: en blockerande tråd läser stdin tills EOF och löser då ut nedstängningen (samma väg som Ctrl+C). Test: starta agenten i `web --no-browser --stop-on-stdin-close` med pipe, stäng pipen, kontrollera exitkod 0 och att `agent.json` är borta – på båda OS.
- E5 `config_tests.rs`: `dotenv_search_order_and_development_fallback` jämför `PathBuf::from("/work/.env")` med `Path::new("/work").join(".env")` – på Windows blir det `\work\.env` mot `/work/.env`; bygg förväntade värden med `join`. `bundled_launcher_is_resolved_relative_to_the_relocated_agent` använder hårdkodat `bin/jaine-agent` och `modelm8/bin/modelm8` → `layout::`-funktioner. `web_copilot_state_is_private_and_reused` blir plattformsneutralt via `is_private_dir`. Alla `env_clear()`-barnprocesstester skickar med `SystemRoot` på Windows.
Klart när: `jaine-agent web` startar på båda OS (med och utan Copilot-binär), öppnar webbläsaren
(eller inte, med `--no-browser`/`JAINE_NO_BROWSER`), skriver `agent.json` och tar bort den vid
Ctrl+C, Ctrl+Break, stängt konsolfönster och stängd stdin (med `--stop-on-stdin-close`) på Windows
samt SIGTERM/SIGHUP/stängd stdin på macOS.
Beror på: fas 0; `agent.json` och Copilot-katalog på Windows dessutom A.

### Spår F – `jaine-agent setup` på Windows
Äger: `src/setup.rs`, `setup_tests.rs`, `agent-rs/scripts/integration_setup.py`.
Steg: ta bort `cfg!(unix)`-spärren; `read_secret` på Windows = `rpassword::prompt_password` med en
`SetConsoleCtrlHandler`-vakt som återställer konsolläget vid Ctrl+C (motsvarar dagens
`sigaction`/`termios`-vakter); `write_config` = `create_parents` + `private_dir` +
`create_new_private` + `sync_all`. `integration_setup.py`: behåll pty-testet på macOS; på Windows
används `pywinpty` (installeras i Windows-CI med `pip install pywinpty==<låst version>`) för samma
scenarier; konfigurationsvägen `%APPDATA%\JAIne\.env`.
Klart när: alla scenarier i `integration_setup.py` gröna på båda OS; filen är privat enligt A.
Beror på: fas 0, A.

### Spår G – Layout, kompatibilitet och diagnostik
Äger: `src/platform/layout.rs`, `src/paths.rs`, `src/compatibility.rs`, `compatibility_tests.rs`,
`src/doctor.rs`, `tests/doctor.rs`.
Steg:
- G0 `paths.rs`: Windows-datakatalogen blir `%LOCALAPPDATA%\JAIne\Data` (beslut i 3.3); testet `windows_user_directories` uppdateras. Görs först i G och mergas tidigt, eftersom K och T följer samma väg.
- G1 `compatibility::validate_manifest`: målkarta `("windows","x86_64") → "windows-x64"`, och nivå 2 `("macos","x86_64") → "macos-x64"`, `("windows","aarch64") → "windows-arm64"`; befintlig `linux-x64` behålls för Linux-CI. Felmeddelandet listar de stödda målen. `Fixture` i testerna använder `layout::agent_binary_name()`/`modelm8_launcher()`; testet `manifest_platforms_are_exact_and_host_specific` utökas med alla mål.
- G2 `layout::modelm8_launch` på Windows enligt 3.1 (direkt `node.exe`), inklusive kontroll att `runtime\node.exe` och `app\dist\index.js` finns. Läser manifestfältet `launch` om modelM8 inför det (J3).
- G3 `doctor.rs`: `executable_file` för `runtime/node[.exe]`; `.env`-kontrollen använder `is_private_file` (varning) på båda OS i stället för `mode & 0o077` bara på Unix.
- G4 `tests/doctor.rs`: fixturen skapar `bin/jaine-agent.exe` (redan `EXE_SUFFIX`), Windows-startfil `.cmd` och `node.exe`-stubb; `#[cfg(any(macos-arm64, linux-x64))]`-spärrar utökas med `windows-x64`; testet med `/bin/sleep` och `libc::kill` ersätts med `mock-mcp` (H) och `process::is_alive`.
Klart när: `doctor` och `doctor --modelm8` ger samma resultat på båda OS mot en syntetisk modelM8-layout.
Beror på: fas 0; G4 dessutom H.

### Spår H – Testinfrastruktur
Äger: `tests/support/mock_mcp.rs`, `tests/support/mock_copilot.rs`, `tests/fixtures/copilot-runtime.py`
(tas bort när mock-copilot är klar), `tests/modelm8_error_logs.rs`, `src/integration_tests.rs`.
Steg:
- H1 `mock-mcp`: Rust-port av sh-mocken i `mcp.rs:1175-1199` (alla grenar: `starts`, `calls`, `fail-start`, `hang-start`, `crash-after-init`, `exit`, `delay`, `key-check`, `secret-error`, `secret-rpc`, `secret-stderr`, pid-utskrift). Den hittar sin katalog som kopia i testkatalogen (`std::fs::copy(target/debug/examples/mock-mcp[.exe])` + katalogen = `current_exe().parent()`), eftersom modelM8-miljön töms.
- H2 `mock-copilot`: Rust-port av `copilot-runtime.py` (Content-Length-JSON-RPC, alla metoder och kvitton; hjälpprocessen för städtestet startas som `current_exe` i ett "sov"-läge).
- H3 `tests/modelm8_error_logs.rs`: skicka `SystemRoot` vid `env_clear()` på Windows.
- H4 `integration_tests.rs`: de 18 `#[cfg(unix)]`-testerna delas – semantiken (gränser, isolering, idempotens, omstart) blir plattformsneutral; rättighets- och symlänkassertioner hamnar i `#[cfg(unix)]`- respektive `#[cfg(windows)]`-block (Windows: `icacls`, `mklink /J`). Testet `project_list_unsupported_platform_fails_closed` (`#[cfg(not(unix))]`, rad 3825) tas bort när B3 är mergat.
Klart när: inga Python- eller sh-fixturer används av `cargo test`; Windows-CI kör samma testantal som macOS minus explicit OS-specifika tester.
Beror på: fas 0 (H1–H3); H4 dessutom A, B3.

### Spår I – Paketering, verifiering och release (Python)
- **I1 modelM8-låset** – äger `scripts/fetch_modelm8.py`, `scripts/test_fetch_modelm8.py`, `modelm8.lock.json`, `verify_modelm8_pair.py`: `TARGETS` från `platforms.py`; låsschemat tillåter `platforms`-nyckeln `windows-x64` (och nivå 2) utöver befintliga `linux-x64`; arkiv `.tar.gz` eller `.zip`; uppackning med `tarfile`/`zipfile` (med skydd mot `..`, absoluta vägar och länkar) i stället för `tar`-processen; startfilskontroll `bin/modelm8` (macOS, körbar) respektive `bin/modelm8.cmd` + `runtime/node.exe` (Windows). Lägg in riktiga Windows-hashar när spår J har publicerat.
- **I2 Distributionsbygget** – äger `scripts/build_distribution.py`, `scripts/test_build_distribution.py`, `test_plugin_jar_shaded.py`, `packaging/windows/` (ny; `packaging/macos/` orörd): värdkarta från `platforms.py`; `--plugin-jar` (sedan #129 med klasslistan `AgentClient, ChangeFollower, JaineChatPanel, JaineConfig, JaineIcon, JaineSidebar`) fungerar oförändrat på Windows, men JAR-kontrollen jämför `jaine.properties` byte för byte och kräver därför `.gitattributes` från fas 0; `jaine-agent.exe`; Copilot och startfil för båda nivå 1-målen; `chmod` bara på macOS; nytt `--archive`-steg som skapar `.zip` (Windows) eller `.tar.gz` deterministiskt (sorterade poster, fast tidsstämpel) – CI:s `tar`-anrop ersätts. Kontroll att ingen sökväg i Windows-paketet relativt rot är längre än 200 tecken. `packaging/windows/Starta JAIne.cmd`:
  ```bat
  @echo off
  cd /d "%~dp0"
  "bin\jaine-agent.exe" web
  set status=%errorlevel%
  if not "%status%"=="0" (
    echo.
    echo JAIne kunde inte starta ^(felkod %status%^). Se README.md, avsnittet Felsökning.
    pause
  )
  exit /b %status%
  ```
- **I3 Verifieringsskripten** – äger `scripts/verify_distribution.py`, `verify_grounded_review.py`, `verify_web_writes.py`, `test_verify_distribution.py`, `scripts/proc.py` (ny): gemensam hjälpmodul för att starta agenten (`CREATE_NEW_PROCESS_GROUP` på Windows), stoppa den (`CTRL_BREAK_EVENT` resp. `SIGTERM`), basmiljö per OS (Windows: `SystemRoot` m.fl., `USERPROFILE`, `APPDATA`, `LOCALAPPDATA` pekade in i testkatalogen; macOS: `HOME`), datakatalog per OS (`Library/Application Support/JAIne/Data` resp. `AppData\Local\JAIne\Data`), `JAINE_NO_BROWSER=1` i stället för `open`-stubben, `.cmd`-stubbar i stället för `#!/bin/sh` på Windows. Startfilstestet: macOS som idag (SIGHUP på processgruppen); Windows: starta `Starta JAIne.cmd` i en ny konsol (`CREATE_NEW_CONSOLE`), stäng konsolfönstret (`taskkill /PID <cmd.exe-pid>` utan `/F` skickar WM_CLOSE, som ger agenten `CTRL_CLOSE_EVENT`; fungerar det inte på runnern används `CTRL_BREAK_EVENT` och stängningsfallet testas manuellt, rad 10 i avsnitt 10) och kontrollera att agenten och modelM8 är borta (`OpenProcess` via `ctypes`). `verify_distribution.verify` kör webbläget och `verify_web_writes` på båda OS. `test_verify_distribution.py`: `mock.patch.object(os, "killpg", …, create=True)` så att testet går på Windows. Linux-grenen i skripten lämnas som den är.
- **I4 Release** – äger `scripts/publish_release.py`, `scripts/test_publish_release.py`, `.github/workflows/agent-release.yml` och ett nytt `scripts/sync_version.py` (repo-rot) – fullständig utformning i 3.5:
  - `sync_version.py [--check]`: håller `agent-rs/Cargo.toml`, `tray/package.json`, `tray/src-tauri/Cargo.toml`, `tray/src-tauri/Cargo.lock` och `tray/src-tauri/tauri.conf.json` på samma version (motsvarar rawlabelprints `sync-version.mjs`, men utökat till agenten). `verify-tag` använder `--check` och kräver taggen `v<version>`.
  - Jobb: `verify-tag` → `build-and-test` (anropar `agent-ci.yml` och `agent-windows-ci.yml`, som laddar upp de testade distributionerna) → `tray-macos` (laddar ned `jaine-macos-arm64`, packar upp till `tray/dist/jaine`, `npm run tauri -- build --bundles app,dmg --config src-tauri/tauri.updater.conf.json` med samma två secrets ur miljön `release`; ger `.dmg`, `JAIne.app.tar.gz` och `.app.tar.gz.sig`) och `tray-windows` (laddar ned `jaine-windows-x64` till `tray\dist\jaine`, `npm run tauri -- build --bundles nsis --config src-tauri/tauri.updater.conf.json` med `TAURI_SIGNING_PRIVATE_KEY` och `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` ur GitHub-miljön `release`) → `publish`.
  - `publish_release.py` publicerar, per fil med `.sha256`: `jaine-agent-<v>-macos-arm64.tar.gz`, `jaine-agent-<v>-windows-x64.zip`, `JAIne_<v>_aarch64.dmg`, `JAIne_<v>_aarch64.app.tar.gz` (Tauri döper filen till `JAIne.app.tar.gz` utan version; skriptet byter namn så att varje release har unika, stabila namn), `JAIne_<v>_x64-setup.exe` och `latest.json`. Befintlig logik behålls: lägg bara till saknade filer och kräv samma hash för filer som redan finns. Skriptet skapar `latest.json` själv i Python (inte `jq`) med `version`, `platforms.windows-x86_64.{signature,url}`, `platforms.darwin-aarch64.{signature,url}` och `pub_date` = taggens commit-tid, inte "nu". Det gör filen byte-identisk vid ett omkört jobb, vilket hash-kontrollen kräver. `.sig`-filen publiceras inte separat, eftersom signaturen finns i `latest.json`.
  - Förhandsversioner (`v0.6.0-beta.1`) markeras som prerelease, som i dag. Uppdateringsadressen `releases/latest/download/latest.json` pekar alltid på senaste stabila release, så förhandsversioner når aldrig vanliga användare automatiskt.
  - Tester: `test_publish_release.py` utökas med sex filer och ett deterministiskt `latest.json` med båda plattformarna. Ett test kontrollerar att en omkörning inte laddar upp något, och ett att ett ändrat `latest.json` stoppas före uppladdning.
Klart när: CI bygger, packar upp och verifierar distributionen på båda OS; release-arbetsflödet kan
köras torrt (`publish_release.py` mot en fejkad `gh` i testerna) med två arkiv.
Beror på: I1 ← J (riktiga Windows-hashar; till dess syntetiska paket i testerna); I2 ← I1, D3, G;
I3 ← I2, E, B2, C1; I4 ← I3.

### Spår J – modelM8 uppströms (repo `janolss/modelM8`)
Äger: det repot. Steg:
- J1 `scripts/package-runtime.mjs`: mål `windows-x64` med `node-v26.8.1-win-x64.zip` (hash i `node-runtime-lock.json` under `additionalTargets`), `runtime\node.exe`, `runtime\LICENSE`, `bin\modelm8.cmd`:
  ```bat
  @echo off
  set MODELM8_ENV=production
  "%~dp0..\runtime\node.exe" "%~dp0..\app\dist\index.js" %*
  ```
  Beroendekontrollen (`otool`/`ldd`) ersätts på Windows med en kontroll att `node.exe` är signerad av OpenJS (`Get-AuthenticodeSignature`); arkivet `.zip`.
- J2 Ny `scripts/package-windows-x64.mjs`; CI- och release-jobb på `windows-2025`.
- J3 (rekommenderat) manifestfältet `"launch": {"program": "runtime/node", "args": ["app/dist/index.js"], "env": {"MODELM8_ENV": "production"}}` så att JAIne inte behöver hårdkoda layouten. G2 läser fältet om det finns, annars den fasta layouten.
- J4 `jaine-compatibility.json` får den nya JAIne-versionen när fas Z bumpar versionen.
- J5 (nivå 2) `macos-x64`, `windows-arm64`.
Klart när: release `v2.0.6` (eller nästa) har `modelm8-<v>-windows-x64.zip` med publicerad SHA-256.
Beror på: inget i JAIne; kan starta direkt.

### Spår K – Pluginet
Äger: `plugin/**`.
Steg:
- K0 `JaineConfig.agentFile()`: Windows-vägen blir `%LOCALAPPDATA%\JAIne\Data\agent.json` (i dag `…\JAIne\agent.json`), i takt med G0.
- K1 `JaineConfig.announcedAgent`: på filsystem utan `posix`-vy kontrolleras `agent.json` med `AclFileAttributeView`: ägare = `UserPrincipalLookupService.lookupPrincipalByName(System.getProperty("user.name"))` och inga ACL-poster för andra än ägaren, `NT AUTHORITY\SYSTEM` och `BUILTIN\Administrators`; annars `null` (i dag accepteras filen utan kontroll på Windows).
- K2 `PluginConfigTest`: POSIX-delen körs när `FileSystems.getDefault().supportedFileAttributeViews().contains("posix")`, ACL-delen när `"acl"` finns.
- K3 `scripts/build.ps1` och `scripts/fetch-ef.ps1` med samma logik som `build.sh` och `fetch-ef.sh` (URL och SHA-256 flyttas ur `fetch-ef.sh` till en ny `plugin/scripts/ef.lock` som båda skripten läser, så att det bara finns en källa), för Windows-användare utan Git Bash. `install-ef-deps.ps1` behövs inte längre för bygget eftersom EF-JAR:en hämtas; `install-ef-deps.sh` lämnas för den som vill bygga mot en lokal MT-installation.
- K4 `BuildScriptTest`: kör `build.ps1` med en stub-`mvn.cmd` när `pwsh` finns.
- K5 Plugintesterna körs nu i CI på båda OS, eftersom `fetch-ef.sh` ger EF-JAR:en (V11): macOS-jobbet bygger redan pluginet sedan #129; Windows-jobbet får samma steg i fas 0. `ChangeFollower` och `JaineIcon` (nya i #129) är ren Java/Swing utan OS-beroenden.
Klart när: plugintesterna gröna i CI på Windows och macOS; `agent.json` från en Windows-agent hittas och accepteras.
Beror på: fas 0 (`.gitattributes`); verklig verifiering kräver E och A.

### Spår L – CI
Äger: `.github/workflows/agent-ci.yml`, `agent-windows-ci.yml`.
Steg:
- L1 Windows-jobbet bygger distributionen (`--target x86_64-pc-windows-msvc`, `--plugin-jar` med pluginet från fas 0-steget), packar `.zip`, packar upp i en ny katalog under `%RUNNER_TEMP%`, kör `verify_distribution.py`, `verify_grounded_review.py`, `verify_web_writes.py`, `verify_modelm8_pair.py`, `Get-FileHash` för `.sha256`; dessutom `integration_setup.py` (F) och Copilot-verifieringen (D).
- L2 `cargo fmt --check` på båda OS.
- L3 Grindsteg "inga OS-detaljer utanför plattformslagret": `rg -n 'libc::|std::os::(unix|windows)|cfg\((unix|windows|not\(unix\))' agent-rs/src --glob '!platform/**' --glob '!*_tests.rs' --glob '!integration_tests.rs'` ska vara tomt (aktiveras när B, C, F är klara).
- L4 Rapportsteg som listar kvarvarande `ignore = "W-`.
- L5 (nivå 2) en x64-macOS-runner och `windows-11-arm`.
`agent-linux-ci.yml` ändras inte. `tray-ci.yml` ägs av spår T.
Beror på: fas 0; L1 dessutom I2–I3.

### Spår T – Tray-appen på Windows (`tray/`)
Äger: `tray/**`, `.github/workflows/tray-ci.yml`. Tray-appen är ett eget Cargo-projekt (egen
`Cargo.lock`, verktygskedja 1.100.0) och kan inte använda agentens `src/platform/`; den får en egen
liten OS-modul. Agentens kontrakt används bara via kommandoraden och HTTP-API:et.
Steg:
- T1 `src-tauri/src/os/{mod,unix,windows}.rs` (ny): `data_dir()` som matchar agentens `paths.rs` (macOS `~/Library/Application Support/JAIne/Data`, Windows `%LOCALAPPDATA%\JAIne\Data`, se 3.3) i stället för de hårdkodade macOS-vägarna i `lib.rs` (`start_agent`, `stop_orphan`-anropet); `agent_exe(root)` = `bin/jaine-agent[.exe]` (`runtime.rs`, `supervisor.rs`, `lib.rs` använder i dag `bin/jaine-agent`); `conciliate_dir()` för `plugin::find_ext_dir` (macOS `~/.2conciliate`; Windows-platsen avgörs enligt 9.3).
- T2 `runtime.rs`: på Windows ingen kopiering – `agent_root` returnerar resurskatalogen direkt (motivering i 3.3); `private_dir` (`DirBuilderExt`) och `ditto` blir `#[cfg(target_os = "macos")]`. Testerna delas likadant.
- T3 `supervisor.rs`: starta agenten med `web --no-browser --stop-on-stdin-close`, `stdin(Stdio::piped())` och på Windows `CREATE_NO_WINDOW` (annars öppnas ett konsolfönster från GUI-appen). `stop()` stänger stdin, väntar `wait`, och dödar först därefter (`Child::kill`). `libc::kill(SIGTERM)` försvinner. `stop_orphan`/`runs()` (`/bin/ps`, `libc::kill`) behövs inte längre med stdin-mekanismen och tas bort på båda OS – en tray som kraschar stänger stdin, och agenten avslutar sig själv. Sh-skripten i testerna ersätts med en liten testbinär (`examples/fake-agent.rs`) som tolkar samma argument, skriver startraden och väntar på stdin-EOF.
- T4 `lib.rs`: `signal-hook` (SIGINT/SIGTERM/SIGHUP) blir `#[cfg(unix)]`; på Windows räcker `RunEvent::Exit` (Avsluta i menyn, utloggning) eftersom stdin-stängningen sköter resten. `MacosLauncher::LaunchAgent` påverkar bara macOS; `tauri-plugin-autostart` använder registret (`HKCU\…\Run`) på Windows. `icon_templated` är macOS-begrepp – på Windows används `icons/tray.png` som vanlig ikon (template-bilden är svart; ta fram en ljus variant för mörkt aktivitetsfält i `icon-src/make_icons.py`). Notiser via `tauri-plugin-notification` kräver på Windows en installerad app (AppUserModelID), dvs. de fungerar i NSIS-installationen men inte vid `tauri dev`.
- T5 `Cargo.toml`: `libc` och `signal-hook` till `[target.'cfg(unix)'.dependencies]`; inga nya beroenden för Windows behövs om stdin-mekanismen används (`CREATE_NO_WINDOW` sätts via `std::os::windows::process::CommandExt`).
- T6 `tauri.conf.json`: `bundle.targets` blir `["app", "dmg", "nsis"]`; `bundle.windows.nsis.installMode = "currentUser"`; `bundle.windows.webviewInstallMode = {"type": "downloadBootstrapper"}` (WebView2 saknas på en del Windows 10-installationer); resursen `jaine` läggs under `bundle.resources` så att den gäller båda OS (i dag bara `bundle.macOS.files`). `icons/icon.ico` finns redan.
- T7 `scripts/build.ps1` (ny) motsvarande `build.sh`: `fetch-ef.ps1` + `build.ps1` för pluginet, `python build_distribution.py tray\dist\jaine --plugin-jar …`, `npm ci`, `npm run tauri -- build --bundles nsis`.
- T8 `tray-ci.yml`: matris `macos-15` och `windows-2025` för `npm run lint` och `npm test`; Windows-jobbet bygger dessutom installeraren med en syntetisk `dist/jaine` (agentbygget görs i agentens CI) och laddar upp den som artefakt; macOS-jobbet bygger `.app` på samma sätt och kör `codesign --verify --deep --strict` på den (ad hoc-signaturen, 3.5 punkt 6). Båda jobben skriver ut storleken på installeraren respektive `.app.tar.gz`, som underlag för gränsen i 3.5 punkt 1.
- T9 `README.md` för tray: Windows-avsnitt (installerare, SmartScreen för osignerad installerare, var agenten körs från, autostart, plugin-aktivering, uppdateringar).
- T10 Uppdaterarkonfiguration (beslut och motivering i 3.5): `tauri.conf.json` får `plugins.updater` med `pubkey` (JAIne:s egen nyckel), `endpoints: ["https://github.com/janolss/jaine/releases/latest/download/latest.json"]` och `windows.installMode: "passive"`; `bundle.windows.nsis.languages: ["Swedish", "English"]`. `bundle.macOS.signingIdentity: "-"` (ad hoc, 3.5 punkt 6). Ny `src-tauri/tauri.updater.conf.json` med bara `{"bundle": {"createUpdaterArtifacts": true}}`, som används av release-byggena på båda OS (CI-byggen förblir utan uppdaterarartefakter).
- T11 `Cargo.toml`: `tauri-plugin-updater = { version = "2", default-features = false, features = ["rustls-tls", "system-proxy"] }`; `ureq` behåller sina features (bara `json`, eftersom uppdateringskontrollen går via uppdaterarpluginet och tray-appen själv bara pratar med `127.0.0.1`). `lib.rs` registrerar `tauri_plugin_updater::Builder::new().build()`.
- T12 `src-tauri/src/update_check.rs` (ny), byggd efter rawlabelprints men förenklad: `updater().check()` 30 s efter start och sedan var 6:e timme på båda OS (ingen GitHub API-kontroll, eftersom `latest.json` har båda plattformarna); vid ny version `download()` (signaturen verifieras mot `pubkey`), notis och menyraden *Starta om och uppdatera till vX* direkt under statusraden; vid fel i nedladdning eller installation menyraden *Ny version vX – öppna release-sidan* med den fasta adressen `https://github.com/janolss/jaine/releases/latest`. Svenska texter.
- T13 **Stoppa agenten före installation (båda OS).** Före `update.install(bytes)` anropas `agent.stop(10 s)` och tray-appen kontrollerar att agentprocessen har avslutats. På macOS krävs det för att den nya versionen ska kunna starta sin agent (3.5 punkt 8); på Windows dessutom av följande skäl. Annars är `jaine-agent.exe`, `node.exe` och `copilot.exe` öppna och NSIS kan inte skriva över dem. NSIS-installerarens `CheckIfAppIsRunning` tittar bara på huvudprogrammet (`jaine-tray.exe`), inte på barnprocesserna. Misslyckas stoppet visas ett fel i stället för att installationen startas. Tauris `install` avslutar processen på Windows utan att `RunEvent::Exit` säkert hinner köras, så stoppet kan inte läggas där.
- T14 Inställningsfönstret får kryssrutan *Sök efter uppdateringar* (sparas i `tray.json` bredvid `notify`; standard på). Det är tray-appens enda trafik utanför datorn utöver Copilot, och README:n ska säga det.
- T15 Versionssynk: `tray/package.json`, `tray/src-tauri/Cargo.toml`, tray-posten i `tray/src-tauri/Cargo.lock` och `tauri.conf.json` ska ha samma version som `agent-rs/Cargo.toml` (kontrolleras av skriptet från I4; `tray-ci.yml` kör kontrollen).
Tester: `cargo test` för tray på båda OS; T3-testerna (adress från startraden, stopp via stdin, krasch med sista felrad, agent som ignorerar stopp dödas) körs mot `fake-agent` på båda OS.
Klart när: tray-appen installeras med NSIS på Windows, startar agenten utan konsolfönster, visar
status, sparar 2c8-inställningar, startar Copilot-inloggning, startar om och avslutar agenten utan
kvarlämnade processer; när tray-processen dödas via Aktivitetshanteraren avslutas agenten inom några
sekunder och `agent.json` tas bort.
Beror på: fas 0 (flaggan `--stop-on-stdin-close` i argumenttolkningen), E6 (beteendet), A
(`agent.json` på Windows), I2 (distributionen som buntas). T1, T2, T4–T6 och T9 kan starta direkt
efter fas 0.

---

## 7. Ägarmatris (alla filer på `b864220` + nya)

`0` = fas 0, bokstav = spår, `Z` = slutfas, `–` = ingen ändring behövs (genomläst, plattformsneutral eller utanför målet).

| Fil | Ägare | Kommentar |
|---|---|---|
| `.gitattributes` (ny) | 0 | |
| `.gitignore` | – | ok |
| `README.md` | Z | "Try it on a Mac" → macOS och Windows |
| `package-lock.json` | – | tom rot-låsfil |
| `.github/workflows/agent-ci.yml` | L | |
| `.github/workflows/agent-linux-ci.yml` | – | lämnas orörd |
| `.github/workflows/agent-windows-ci.yml` (ny) | 0, sedan L | |
| `.github/workflows/agent-release.yml` | I4 | inklusive tray-jobben och publiceringen av `latest.json` |
| `scripts/sync_version.py` (ny, repo-rot) | I4 | |
| `.github/workflows/tray-ci.yml` | T | |
| `tray/**` (README, package.json, scripts, src-tauri, ui, icon-src, ikoner) | T | inklusive `update_check.rs` och `tauri.updater.conf.json` (nya); `ui/*` får kryssrutan från T14; låsfilerna ändras bara av T5/T11 |
| `docs/architecture.md` | Z | "Deployment": lägg till OS |
| `docs/consume-tools.md` | – | |
| `docs/history/poc-plan.md`, `poc-notes.local.md.example` | – | historik |
| `agent-rs/Cargo.toml`, `Cargo.lock` | 0 | |
| `agent-rs/.cargo/config.toml` (ny) | 0 | |
| `agent-rs/README.md`, `DISTRIBUTION.md`, `docs/*.md` (7 st) | Z | se avsnitt 8 |
| `agent-rs/.env.example` | E | standardmodell, `JAINE_COPILOT_CLI` med `.exe` |
| `agent-rs/modelm8.lock.json` | I1 | |
| `agent-rs/packaging/macos/Starta JAIne.command` | – | |
| `agent-rs/packaging/windows/*` (ny) | I2 | |
| `agent-rs/third-party/copilot-cli-LICENSE.md` | – (D verifierar hash) | |
| `src/platform/**` (ny) | 0 skapar; A (`private_fs/windows*`), C3 (`process/windows*`), D (`trust/**`), E (`shell/**`), G (`layout.rs`) | |
| `src/main.rs` | 0 | inget spår rör den efter fas 0 |
| `src/changes.rs` (ny i #129) | – | ändringsflödet ligger i minnet, inga filer eller OS-anrop |
| `src/config.rs`, `config_tests.rs` | E | |
| `src/paths.rs` | G | |
| `src/setup.rs`, `setup_tests.rs` | F | |
| `src/session_disk.rs`, `sessions_persistence_tests.rs` | B1 | |
| `src/sessions.rs` | – efter fas 0 | logik plattformsneutral |
| `src/journal.rs`, `journal_tests.rs` | B2 | |
| `src/projects.rs`, `projects_disk_tests.rs` | B3 | |
| `src/settings_store.rs`, `src/saved_chats.rs`, `src/simple_web.rs` + `_tests.rs` | B4 | fas 0 gör enradsändringen i `running_agent` (steg 11b) före B4 |
| `src/mcp.rs`, `mcp_tests.rs`, `src/doctor_modelm8.rs` | C1 | |
| `src/copilot.rs`, `src/copilot_tests.rs` | C2 | |
| `src/compatibility.rs`, `compatibility_tests.rs`, `src/doctor.rs` | G | |
| `src/web.rs`, `chat.rs`, `approvals.rs`, `grounded.rs`, `provider.rs`, `ollama.rs`, `tools.rs`, `catalogue.rs`, `warmup.rs`, `timing.rs` | – | plattformsneutrala. Undantag: testet `decisions_and_outcomes_are_written_down` i `approvals.rs` (rad 1517, `#[cfg(unix)]`) ägs av B2 |
| `src/integration_tests.rs` | H | |
| `tests/doctor.rs` | G | fas 0 uppdaterar usage-assertionen (rad 780-786) för `--stop-on-stdin-close` |
| `tests/modelm8_error_logs.rs` | H | |
| `tests/support/mock_mcp.rs`, `mock_copilot.rs` (nya) | 0 skapar, H fyller | |
| `tests/fixtures/copilot-runtime.py` | H (tas bort) | |
| `tests/fixtures/copilot_host_loop_probe.rs` | C2 | använder fixturen via `fixture()` |
| `tests/fixtures/copilot_byok_inherited.rs`, `tests/*.md` | – | medvetet macOS-only (sandbox-exec) |
| `web/*.js`, `*.html`, `*.css`, `*.test.cjs` | – | plattformsneutrala (Segoe UI finns redan i typsnittslistan) |
| `scripts/platforms.py` (ny) | 0, värden D/I1 | |
| `scripts/fetch_copilot.py`, `test_fetch_copilot.py` | D | |
| `scripts/fetch_modelm8.py`, `test_fetch_modelm8.py`, `verify_modelm8_pair.py` | I1 | |
| `scripts/build_distribution.py`, `test_build_distribution.py`, `test_plugin_jar_shaded.py` | I2 | |
| `scripts/verify_distribution.py`, `verify_grounded_review.py`, `verify_web_writes.py`, `test_verify_distribution.py`, `proc.py` (ny) | I3 | |
| `scripts/publish_release.py`, `test_publish_release.py` | I4 | |
| `scripts/integration_setup.py` | F | |
| `experiments/copilot-sdk-offline-probe/**` | – | fristående macOS-experiment, ingår inte i bygget |
| `plugin/**` | K | `MANIFEST.MF`, `service-declaration.xml`, `jaine.properties`, `pom.xml`, `JaineSidebar`, `AgentClient`, `JaineChatPanel`, `ChangeFollower`, `JaineIcon`, `fetch-ef.sh` och alla testfiler utom `PluginConfigTest`/`BuildScriptTest` behöver inga ändringar |

---

## 8. Fas Z – integration, dokumentation och release

Ägare: en person. Startar när A–L (nivå 1) är mergade. Uppskattning: 2–3 dagar + manuell testning.

1. Ta bort sista `W-`-markeringarna; L3-grinden aktiveras.
2. Dokumentation (engelska, enligt repots regel):
   - `README.md`: "Getting started" för macOS och Windows.
   - `agent-rs/DISTRIBUTION.md`: installation per OS (plats, uppackning, SmartScreen/`Unblock-File` på Windows, `xattr` på macOS), start, uppdatering, avinstallation, katalogtabell (`~/Library/Application Support/JAIne`, `%APPDATA%\JAIne`, `%LOCALAPPDATA%\JAIne\Data`), Copilot-inloggningens lagring (Keychain / Windows Credential Manager), felsökningstabell med OS-specifika rader. Meningen om att Linux bara är en CI-kontroll står kvar.
   - `docs/configuration.md`: ta bort "not supported on Windows yet" för `setup`, persistenta sessioner och projekt; `--stop-on-stdin-close`; Windows-miljön för modelM8; Copilot-hash per plattform.
   - `docs/storage.md`: Windows-semantiken från 3.2 (ACL, reparse-punkter, `sync_dir`).
   - `docs/diagnostics.md`: `doctor` på Windows.
   - `docs/development.md`: bygg och test på Windows, NASM/MSVC, `pywinpty`, nya mockar.
   - `plugin/README.md`: Windows-sökvägar (`ext\`), PowerShell-skripten.
   - `agent-rs/docs/configuration.md` och `web-ui.md`: `--stop-on-stdin-close`.
3. Versionsbump `Cargo.toml`, `tray/package.json`, `tray/src-tauri/Cargo.toml` och `tauri.conf.json` → `0.6.0`; modelM8 (J4) lägger till kompatibilitetsposten; I1 uppdaterar låset till den nya modelM8-releasen.
4. Manuell testmatris (avsnitt 10) på riktiga maskiner.
5. Skapa uppdateringsnyckeln (3.5 punkt 4), lägg in den publika delen (T10) och de hemliga värdena i GitHub-miljön `release`. Tagga `v0.6.0-beta.1` och kontrollera hela kedjan: fem filer + `latest.json`, och att `latest.json` inte används eftersom det är en förhandsversion. Tagga sedan `v0.6.0`.
6. Uppdateringsprov på båda OS: installera `v0.6.0`, publicera `v0.6.1` och kontrollera att tray-appen hittar, laddar ned, stoppar agenten, installerar och startar om (rad 17–19 och 21 i avsnitt 10).

---

## 9. Ordning och vågor

```
Våg 0 (seriellt):  FAS 0
                      │
Våg 1 (parallellt):  A   B1 B2 B3 B4   C3   D   E   F   G   H(1–3)   I1(syntetiskt)   J   K   T(1,2,4–6,9)
                      │                 │    │   │       │   │
Våg 2 (parallellt):  H4   C1 (←G,H,C3)   C2 (←C3,D,H)   I2 (←I1,D3,G)   T3 (←E6)
                                                 │
Våg 3:               I3 (←I2,E,B2,C1)   L1 (←I3)   T7–T8, T10–T15 (←I2)   I1 riktiga hashar (←J)
Våg 4:               I4 (←L1, T8) → FAS Z (nyckel, beta-release, uppdateringsprov)
```

Kritisk väg: fas 0 → A → B2/C1 → I3 → L1 → Z, parallellt med J → I1. Med 5–6 personer:
fas 0 (3 d) + våg 1 (5–8 d) + våg 2 (4 d) + våg 3 (4 d) + våg 4/Z inkl. beta-release och uppdateringsprov (5 d) ≈ 4,5 veckor.

Grova uppskattningar per spår: A 5 d, B1 2 d, B2 1 d, B3 3 d, B4 1 d, C1 2 d, C2 3 d, C3 3 d,
D 2 d, E 3 d, F 2 d, G 2 d, H 5 d, I1 2 d, I2 2 d, I3 3 d, I4 3 d, J 3 d, K 2 d, L 2 d, T 9 d.

### 9.1 Mergeregler per PR
- Grön CI på macOS, Windows och det befintliga Linux-jobbet (Windows får ha kvar `W-`-markeringar som inte tillhör PR:ens spår).
- Diffen rör bara filer i spårets rad i ägarmatrisen.
- Rebasa på `main` före merge; konflikter i filer utanför ägarmatrisen = PR:en har brutit regel 2.

### 9.2 Gemensamma kontrakt som inte får ändras efter fas 0 utan beslut
API:erna i 3.1, `platforms.py`-nycklarna, `--no-browser`/`JAINE_NO_BROWSER`,
`--stop-on-stdin-close`, startraden `Öppna JAIne: http://127.0.0.1:<port>/simple/#<token>` (tray-appen
tolkar den, `tray/src-tauri/src/agent_api.rs:51-55`), distributionslayouten i 3.3,
felmeddelandetexterna från `private_fs` (testerna jämför dem).

### 9.3 Öppna punkter och exakt hur de avgörs
| Punkt | Avgörs av | Steg |
|---|---|---|
| MSVC-bygge av `aws-lc-sys` kräver NASM? | Fas 0 | Windows-CI-jobbet; grönt med eller utan `choco install nasm`. |
| Ollama-tagg för Windows | E3 | CI-steg på Windows: `curl -fsI https://registry.ollama.ai/v2/library/gemma4/manifests/12b` (byt tagg tills 200). `ollama.com` är blockerat från den här sessionens nätverk, därför står ingen tagg fast i planen. |
| Modeling Tools `ext`-katalog på Windows (för tray-appens *Aktivera plugin* och README:ns installationsinstruktion) | T1 | Kör `Get-ChildItem -Recurse -Directory -Filter ext` under `%USERPROFILE%\.2conciliate` och `%LOCALAPPDATA%` på en Windows-dator med MT; sätt `conciliate_dir()` efter resultatet. (EF-JAR:ens plats behövs inte längre för bygget, se V11.) |
| Ber Tauris macOS-uppdaterare om administratörslösenord när `/Applications` inte är skrivbar för ett standardkonto, eller misslyckas den? | T12 | Rad 21 i avsnitt 10 på ett standardkonto; oavsett utfall finns reservvägen via release-sidan (3.5 punkt 7). |
| WebView2 på målmaskinerna | T6 | `downloadBootstrapper` täcker saknad WebView2; testas på en Windows 10-maskin utan Edge-uppdateringar (rad 15 i avsnitt 10). |
| Copilot CLI:s inloggningslagring på Windows med JAIne:s miljö | C2/D | Manuellt test (avsnitt 10, rad 6) – inloggning, omstart av JAIne, "Inloggad" ska visas. |
| Windows-runner för arm64 | L5 | Nivå 2. |

---

## 10. Manuell testmatris före release (varje rad på macOS arm64 och Windows x64)

| # | Test | Förväntat |
|---|---|---|
| 1 | Ladda ned arkiv + `.sha256`, verifiera, packa upp på rekommenderad plats | Hash ok; Windows: `Unblock-File` behövs bara om SmartScreen klagar |
| 2 | Dubbelklicka startfilen | Terminal/konsol öppnas, webbläsaren öppnar `/simple/` |
| 3 | Inställningar: 2c8-adress + nyckel, "Tillåt ändringar" | modelM8 startar, repon listas; `web-2c8.json`/`.key` privata (Windows: `icacls` visar bara användare+SYSTEM) |
| 4 | Ollama-chatt med strömmat utkast och avbryt | Fungerar; inga kvarlämnade processer |
| 5 | Skrivning med godkännande + "Godkänn alla i sessionen" | Ändringen syns i 2c8; `approvals.jsonl` har beslut + resultat |
| 6 | Copilot: Logga in, starta om JAIne | "Inloggad" efter omstart; modeller listas; chatt fungerar |
| 7 | Spara chattar, öppna efter omstart | Chatten finns och fortsätter |
| 8 | Öppna projekt och källor (`/ui/`), skapa projekt, ladda upp källa, redigera artefakt | Fungerar (Windows hade 503 tidigare) |
| 9 | Pluginet i MT hittar agenten via `agent.json` | Status "ansluten" utan inmatning |
| 10 | Stäng terminal-/konsolfönstret | Agent, modelM8 och Copilot-processer borta; `agent.json` borttagen |
| 11 | `jaine-agent setup`, sedan `jaine-agent`, sedan `jaine-agent doctor --modelm8` | `.env` privat; agenten startar; doctor OK |
| 12 | `JAINE_PERSIST_SESSIONS=true`, starta om mitt i en chatt | Sessionen finns kvar |
| 13 | Lägg distributionen i en katalog som andra kan skriva i (`/tmp`, `C:\JAIne`) | Copilot vägras med begriplig text, webbläget startar ändå (E2) |
| 14 | Tray: installera (`.dmg` resp. NSIS), starta, spara 2c8-inställningar, logga in på Copilot, *Öppna JAIne*, *Starta om*, *Aktivera plugin*, *Avsluta* | Allt fungerar; Windows: inget konsolfönster syns; efter Avsluta finns inga `jaine-agent`/`node`/`copilot`-processer kvar |
| 15 | Tray: döda tray-processen hårt (Aktivitetshanteraren / `kill -9`), starta tray igen | Agenten har avslutat sig själv (stdin stängd), `agent.json` borta, ny start lyckas utan "JAIne körs redan" |
| 16 | Tray: *Starta vid inloggning*, logga ut och in | Tray startar och agenten blir "Körs" |
| 17 | Windows: installerad äldre version, ny release publicerad, starta tray | Inom 30 s: notis och *Starta om och uppdatera till vX*; vid val stoppas agenten, installationen körs passivt utan SmartScreen, tray och agent startar i ny version; data i `%LOCALAPPDATA%\JAIne\Data` finns kvar |
| 18 | Båda OS: ändra en byte i den publicerade installeraren resp. `.app.tar.gz` (lokal testserver som `endpoints`) | Nedladdningen avvisas med signaturfel, inget installeras |
| 19 | macOS (administratörskonto): äldre version i `/Applications`, ny release publicerad, starta tray | Inom 30 s: notis och *Starta om och uppdatera till vX*; vid val stoppas agenten, bunten byts, appen startar utan Gatekeeper-fråga, ny agentkopia under `runtime/<ny version>` och den gamla är borta; data finns kvar |
| 20 | *Sök efter uppdateringar* avstängd | Ingen trafik till `github.com` från tray-appen |
| 21 | macOS (standardkonto): som rad 19 | Antingen lyckas uppdateringen efter lösenordsfråga, eller visas felet med länk till release-sidan; appen fungerar vidare i gamla versionen |

---

## 11. Bilaga – genomgång per fil (sammanfattning av fynd)

**Rot och CI.** `agent-ci.yml` (macOS, används av release), `agent-linux-ci.yml` (Linux-kontroll,
lämnas), `agent-release.yml` (publicerar bara `jaine-macos-arm64`). Ingen Windows-CI. `.gitignore`
ok. Ingen `.gitattributes`.

**`src/main.rs`.** `open` (rad 2054), `cfg!(unix)` för idempotensnyckel (171), signaler (2091-2117),
`127.0.0.1`-bindning ok, `agent.json` skrivs bara i webbläget.
**`src/config.rs`.** `HOME` krävs (282), Copilot-fel stoppar webbläget (290), standardmodell MLX (8),
test med `/`-sökvägar (580-606) faller på Windows.
**`src/paths.rs`.** Katalogerna för macOS och Windows är redan rätt; `modelm8/bin/modelm8` utan Windows-variant.
**`src/setup.rs`.** Unix-only (`/dev/tty`, `termios`, `sigaction`, `DirBuilderExt`).
**`src/session_disk.rs`.** Hela privata filsystemslagret Unix-only; icke-Unix-stubbarna täcker inte
alla funktioner (orsaken till V1).
**`src/sessions.rs`.** Logik ok; persistenstester Unix (fork/execl, chmod +a, symlänk).
**`src/journal.rs`.** Unix-only, icke-Unix = fel ⇒ inga skrivningar på Windows.
**`src/projects.rs`.** HTTP-delen ok; hela disk-modulen Unix (flock, O_NOFOLLOW, uid/mode/nlink,
hård länk, katalog-fsync); icke-Unix = 503.
**`src/settings_store.rs`, `saved_chats.rs`, `simple_web.rs`.** Använder lagret; på Windows sparas
ingenting och `agent.json` skrivs inte; tester `#[cfg(all(test, unix))]`.
**`src/mcp.rs`.** `env_clear` + Unix-`PATH`; sh-startfil; `kill_on_drop` tar inte barnbarn på Windows;
sh-mock i testerna; `/bin/kill`.
**`src/copilot.rs`.** Hash bara macOS arm64; betrodd katalog Unix; Unix-miljö; processgrupp Unix;
`start_runtime` vägrar uttryckligen på icke-Unix; runtime-katalogen skapas bara på Unix.
**`src/copilot_tests.rs` + fixturer.** Hela filen Unix; CLI-fixturen är ett Python-skript med shebang;
sh-omslag; `libc::kill/getpgid`; `chmod +a` (macOS).
**`src/compatibility.rs`.** Målkarta bara macOS arm64 och Linux x64.
**`src/doctor.rs`, `doctor_modelm8.rs`.** `runtime/node` utan `.exe`; Unix-`PATH`; `.env`-rättigheter
bara Unix. `tests/doctor.rs`: fixtur med sh-skript, `/bin/sleep`, `libc::kill`; spärrad till två mål.
**`src/chat.rs`, `approvals.rs`, `grounded.rs`, `provider.rs`, `ollama.rs`, `tools.rs`, `catalogue.rs`,
`warmup.rs`, `timing.rs`, `web.rs`.** Plattformsneutrala (ett Unix-spärrat journaltest i `approvals.rs`).
**`src/integration_tests.rs`.** 100 tester, 18 Unix-spärrade (lagring/rättigheter/symlänkar), ett
`not(unix)`-test som förväntar 503.
**`tests/modelm8_error_logs.rs`.** `env_clear()` utan `SystemRoot` ⇒ nätverk i agenten går inte att
initiera på Windows.
**`web/`.** Plattformsneutralt.
**`scripts/`.** Värdkartor bara macOS arm64/Linux x64; `tar`-processer; `#!/bin/sh`-stubbar;
`SIGTERM/SIGHUP/killpg`; macOS-datakatalog hårdkodad i `verify_simple_web` och `verify_web_writes`;
`publish_release.py` hårdkodar macOS-arkivet; `integration_setup.py` pty/termios;
`test_verify_distribution.py` patchar `os.killpg` (finns inte på Windows).
**`experiments/`.** Fristående macOS-experiment (sandbox-exec), utanför bygget – lämnas.
**`plugin/`.** Java, portabelt; `JaineConfig` har redan Windows-sökvägen men hoppar över
rättighetskontrollen där; `PluginConfigTest` använder POSIX-rättigheter; byggskripten bash med
macOS-JDK-sökvägar; `BuildScriptTest` hoppar över utan `/bin/bash`.
**modelM8 (uppströms).** Paketering bara macOS arm64/Linux x64, POSIX-startfil, `otool`/`ldd`-kontroller;
källkoden normaliserar redan `\` till `/` i dokumentvägar.

**Tillkommet i #129 (`b864220`).**
- `src/main.rs`: `/v1/changes`, `web --no-browser`/`JAINE_NO_BROWSER`, vägran av andra webbagent. Plattformsneutralt utom `open` (rad 2054).
- `src/changes.rs`: i minnet, neutral.
- `src/settings_store.rs`: `running_agent` med `libc::kill` under `#[cfg(unix)]`, `alive = true` annars; testet använder `std::os::unix::process::parent_id`.
- `src/simple_web.rs`: `web-last-choice.json` via `read_private`/`replace_private` ⇒ sparas inte på Windows förrän A är klart.
- `src/approvals.rs`, `chat.rs`, `tools.rs`, `provider.rs`: godkänn-alla för sessionen omfattar nu allt, providers har visningsnamn – neutralt.
- `web/*`: ny layout, neutral.
- `tests/doctor.rs`: ny usage-text.
- `scripts/build_distribution.py`: nya pluginklasser.
- `.github/workflows/agent-ci.yml`: bygger pluginet med Java 21 och `fetch-ef.sh` och paketerar det.
- `plugin/`: `ChangeFollower`, `JaineIcon`, `ChangeFollowerTest`, `fetch-ef.sh` (bash, `curl`, `shasum`/`sha256sum`) – Java-delen neutral.
- `tray/` (Tauri 2): macOS-only enligt V10; `agent_api.rs` (ureq mot `127.0.0.1`, tolkar startraden) och `status.rs` är neutrala, `plugin.rs` är neutral utom sökvägen `~/.2conciliate/local/<version>/ext`, `ui/` är neutral, `icon-src/make_icons.py` (Pillow) är neutral.
