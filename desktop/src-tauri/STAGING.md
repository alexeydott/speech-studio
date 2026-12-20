# Сборка релиза и staging бандла

## Локальная сборка Windows x64

Для сборки нужны Node.js 24 с npm, стабильный Rust MSVC, Visual Studio Build Tools
с компилятором C++, Windows SDK и CMake. Для запуска нужен WebView2 Runtime.

Из корня репозитория установите зависимости npm и запустите сборку:

```powershell
npm.cmd --prefix frontend ci
npm.cmd --prefix desktop ci
.\scripts\build-windows.ps1
```

Скрипт собирает интерфейс и Release-версию приложения, затем обновляет
`speech-studio.exe` в корне репозитория. Приложение запускается из этой папки
и хранит данные рядом с EXE.

Если установлены Visual Studio 2022 и 2026, а версия CMake ниже 4.2,
перед сборкой выберите генератор для Visual Studio 2022:

```powershell
$env:CMAKE_GENERATOR = 'Visual Studio 17 2022'
```

### Отдельный EXE для первого запуска

Для переносимого **одного файла приложения** без соседнего каталога ресурсов
выполните `.\scripts\build-windows.ps1 -Standalone` после установки зависимостей
сборки. Полученный `speech-studio.exe` можно скопировать в отдельную папку:
локальный сервер встроен, а интерфейс берётся из уже вшитых ресурсов Tauri.
Модели, движки, CUDA и ffmpeg **не входят** в EXE. Они по-прежнему устанавливаются
по выбору в «Первом запуске» / настройках с действующими пинами и SHA‑256;
оболочка не устанавливает их при открытии окна, а управление озвучкой Acting остаётся в режиме «только установленные компоненты».

Этот режим требует полный подписанный комплект из шести официальных x64
Redistributable DLL одного комплекта Visual Studio для app-local развёртывания.
Для EXE, NSIS и ZIP закреплён один комплект Microsoft 14.44.35211.0. Скрипты
сверяют версии, подписи Microsoft и SHA‑256 каждого файла с
[`scripts/windows-crt.psd1`](../../scripts/windows-crt.psd1). На сборочной машине
они ищут точную версию в лицензированной установке Visual Studio. Если её нет,
загружают указанный там пакет с сервера Microsoft, проверяют его SHA‑256
и извлекают только шесть разрешённых DLL без установки VSIX. Комплект остаётся
в кэше сборки `%TEMP%\SpeechStudio-build-msvc`; при повторном использовании
файлы проверяются заново. В git DLL нет, приложение при запуске VSIX не загружает.

При сборке на Windows `build.rs` читает версию из всех шести DLL и требует,
чтобы она совпадала. Автономный EXE проверяет `models/higgs-engine` при запуске.
Если имеющиеся DLL побайтно совпадают со встроенными, он добавляет только
недостающие файлы. Если файлы отличаются, он продолжает запуск только
при наличии всех шести DLL одной более новой версии VC++ 14 x64. Для каждой
проверяются архитектура, исходное имя, версия и подпись Microsoft через
WinVerifyTrust с локальным кэшем. Подмена, несовместимая версия или смесь
разных комплектов приводят к `crt_existing_conflict`. Существующие DLL
не перезаписываются. Проверка релизного EXE через `--check-standalone`
по-прежнему требует точного совпадения извлечённых файлов со встроенными.

При первом запуске автономный EXE подготавливает отдельную проверенную копию
интерфейса, не заменяя обычный `frontend/dist`. Он не устанавливает
системный VC++ или WebView2. На штатной Windows 11
WebView2 обычно уже есть; если его нет, приложение показывает подсказку
воспользоваться обычным установщиком (с прежним WebView2 bootstrap) или
установить официальный WebView2. Автономная копия открывает страницу релизов
для обновления, не запускает NSIS поверх себя и не меняет запись автозапуска
установленной копии.

Проверить автономный файл без открытия окна можно в новой временной папке
на локальном NTFS-диске:

```powershell
$check = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ("SpeechStudio-check-" + [guid]::NewGuid()))
Copy-Item -LiteralPath .\speech-studio.exe -Destination $check.FullName
& (Join-Path $check.FullName 'speech-studio.exe') --check-standalone
$LASTEXITCODE
```

Нужен код `0` и одна строка JSON с `status: "ok"`,
`embedded_ui_verified: true`, `embedded_crt_verified: 6` и версией WebView2.
До обычного запуска этот режим использует только папку проверяемого EXE,
сверяет извлечённые ресурсы, читает версию WebView2 и завершает процесс.
Он не запускает сервер, окно, микрофон, загрузки или обновления и не
трогает автозапуск. При ошибке возвращается код `1` с полем `reason`;
`webview2_unavailable` означает, что текущий WebView2 не найден.
Для повторной проверки используйте новую папку: браузер и само окно
этим режимом не проверяются.

Перед распространением **именно этого EXE** проверьте в отдельной чистой
Windows-среде: прямые зависимости PE не требуют отсутствующего VCRUNTIME
для запуска до распаковки; рядом только EXE; окно первого запуска появляется;
после явного выбора CPU ставится подписанный CPU-компонент, не CUDA;
повторный запуск ничего лишнего не пишет; неполная/чужая локальная папка
DLL и отказ записи не перезаписываются. Без WebView2 должна быть подсказка,
а не молчаливый системный установщик. Детали распространяемых файлов см.
[условия Microsoft для Visual Studio](https://learn.microsoft.com/en-us/visualstudio/releases/2026/redistribution).

## Сборка в GitHub Actions

Перед пушем тега или запуском с `publish=true` обновите README на всех языках,
страницы сайта и документацию по [чек-листу выпуска](../../docs/RELEASE-CHECKLIST.md).

Пуш тега `v<версия>` в `alexeydott/speech-studio` запускает **Windows release**. Тег должен
указывать на коммит из `main`, а его версия должна совпадать с `tauri.conf.json`. Версия с
суффиксом, например `0.5.2-preview`, публикуется как GitHub prerelease.

Для проверочной сборки без публикации откройте **Actions → Windows release → Run workflow**.
Она берёт версию из выбранной ветки и сохраняет файлы в **Artifacts**. Флажок **publish**
позволяет вручную выпустить текущую версию из `main`.

Workflow публикует файлы под тегом `v<версия>`. После проверки опубликованных SHA‑256 он
записывает `latest.json` в ветку `windows-updates`. Windows-сборки читают эту ветку
`alexeydott/speech-studio`, поэтому видят и предварительные релизы. Версия в канале обновлений
движется вперёд по SemVer.

Для подписи обновлений Actions использует секреты `TAURI_SIGNING_PRIVATE_KEY` и
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Публичная часть хранится в `tauri.windows.conf.json`.
Резервная копия ключа и пароля лежит в `%USERPROFILE%\.tauri` под именем
`speech-studio-fork-updater.key` и с суффиксом `.password`.

## Локальная сборка пакетов

Windows-релиз собирает `scripts/build-release.ps1`. Версия берётся из
`desktop/src-tauri/tauri.conf.json` и совпадает с версиями Rust в двух `Cargo.toml`.

`tauri.conf.json` держит `bundle.active` = false (обычный `tauri build` даёт только exe), а его
`beforeBundleCommand` падает с подсказкой для `tauri build --bundles …` и `tauri bundle`: установщик без
ресурсов staging не собрать. `tauri.bundle.conf.json` включает бандл и снимает эту заглушку.

```powershell
# проверка входов без сборки
scripts\build-release.ps1 -DryRun -ModelsSource "F:\AI\Speech Studio"
# тесты + фронт + staging, без tauri build
scripts\build-release.ps1 -StopAfterStaging -ModelsSource "F:\AI\Speech Studio"
# полная сборка с ключом форка из %USERPROFILE%\.tauri
scripts\build-release.ps1 -ReleaseNotes "Изменения в этой версии"
```

Что делает полный прогон:

1. Гейт: фронт (`npm ci` при отсутствии `node_modules`, `npm run test` если такой скрипт есть, `npm run build`),
   затем `cargo test --workspace` и `cargo test --manifest-path desktop/src-tauri/Cargo.toml`. Фронт идёт первым:
   оболочка вшивает `frontend/dist` при компиляции, а `dist` в git не лежит.
2. Staging в `desktop/src-tauri/staging/` (каталог генерируется, в git не попадает): `frontend/dist` и
   `models/higgs-engine` (только VC++-рантайм). Сервер встроен в
   exe оболочки, отдельный `speech-server.exe` в бандл не кладётся.
3. `npm run bundle -- --target x86_64-pc-windows-msvc -- --locked` в `desktop/` собирает
   NSIS-установщик и создаёт подпись обновления.
4. В `release/<версия>/` появляются `speech-studio.exe`, установщик с `.sig`, портативный ZIP,
   `latest.json` и `SHA256SUMS.txt`. Для запуска с нуля используйте установщик или ZIP.
   Отдельный EXE можно положить в рабочую папку Speech Studio с готовыми ресурсами.

`-ModelsSource` позволяет явно указать существующую установку с точными
закреплёнными DLL в `models/higgs-engine`; при несовпадении сборка останавливается.
По умолчанию случайные DLL из папки моделей не используются. Модели, движки,
CUDA и ffmpeg загружает «Первый запуск» (`crates/speech-setup`, `delivery: Download`).

## Раскладка и данные

Установщик и портативный zip кладут ресурсы рядом с `speech-studio.exe`. Оболочка
(`desktop/src-tauri/src/layout.rs`) выбирает каталог данных (`models`, `workspace`, `voices`,
`tools`, профиль WebView2, `temp`):

- рядом с exe, если туда можно писать (проверяется реальной записью);
- иначе `%LOCALAPPDATA%\Speech Studio`; поставляемые ресурсы копируются туда при старте;
- портативная копия (файл `portable.flag` рядом с exe) запасного пути не имеет: недоступная для записи папка — ошибка.

`TEMP`/`TMP` процесса переводятся в `<каталог данных>\temp`, `WEBVIEW2_USER_DATA_FOLDER` — в
`<каталог данных>\webview-data` (если не задан). Автообновление ставит на лету только копию из NSIS-установщика и в ту же
папку (`/D=`); портатив и копия из MSI (msiexec не принимает `/D=`) только открывают страницу релиза.

## NSIS

`installer-english.nsh` и `installer-russian.nsh` — языковые файлы установщика (английский и русский) с понятной
ошибкой WebView2; `installer-hooks.nsi` — пустые хуки установки и удаления.

## Проверка комплекта бандла

Все шесть DLL VC++ runtime (`MSVCP140.dll`, `MSVCP140_1.dll`, `MSVCP140_ATOMIC_WAIT.dll`, `VCOMP140.DLL`, `VCRUNTIME140.dll`,
`VCRUNTIME140_1.dll`) берутся из закреплённых VC143.CRT и VC143.OpenMP; `MSVCP140_1.dll` нужен onnxruntime 1.31. Без него релиз запирает на «Первом запуске»
всех, у кого VC++ Redistributable нет в системе: докачать Bundled-компонент нельзя. Комплект staging (и
распакованного портатива) проверяется по манифесту:

```bash
SPEECH_RELEASE_STAGING="$PWD/desktop/src-tauri/staging" cargo test -p speech-setup --lib tests::the_release_staging_carries_every_bundled_file -- --exact --ignored
```
