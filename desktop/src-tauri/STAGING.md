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

`-ModelsSource` позволяет взять DLL из существующей установки. По умолчанию скрипт использует
`models/higgs-engine` репозитория, если там есть весь комплект, или берёт x64 DLL из Visual Studio
через `vswhere`. Модели, движки, CUDA и ffmpeg загружает «Первый запуск»
(`crates/speech-server/src/setup.rs`, `delivery: Download`).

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

Все пять DLL VC++ runtime (`MSVCP140.dll`, `MSVCP140_1.dll`, `VCOMP140.DLL`, `VCRUNTIME140.dll`,
`VCRUNTIME140_1.dll`) — из одного VC++ Redistributable (например, `VC/Redist/MSVC/<версия>/x64/Microsoft.VC145.CRT`
и `.OpenMP` из Build Tools); `MSVCP140_1.dll` нужен onnxruntime 1.31. Без него релиз запирает на «Первом запуске»
всех, у кого VC++ Redistributable нет в системе: докачать Bundled-компонент нельзя. Комплект staging (и
распакованного портатива) проверяется по манифесту:

```bash
SPEECH_RELEASE_STAGING="$PWD/desktop/src-tauri/staging" cargo test -p speech-setup --lib tests::the_release_staging_carries_every_bundled_file -- --exact --ignored
```
