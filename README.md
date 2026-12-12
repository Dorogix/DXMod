<p align="center">
  <img src="docs/screenshots/01-mods.png" alt="DXMod — список модов" width="800">
</p>

<h1 align="center">DXMod</h1>
<p align="center"><b>Бесплатный менеджер модов для Skyrim Special Edition / Anniversary Edition</b><br>
Открывает сборки Mod Organizer 2 как есть — и умеет больше.</p>

<p align="center">
  <a href="https://github.com/Dorogix/DXMod/releases/latest">Скачать</a> · <a href="https://www.nexusmods.com/skyrimspecialedition/mods/202963">Nexus Mods</a> · <a href="https://dorogix.github.io">Сайт</a> · <a href="#русский">Русский</a> · <a href="#english">English</a> · <a href="https://boosty.to/doryx">Поддержать автора на Boosty</a>
</p>

> Репозиторий: https://github.com/Dorogix/DXMod

---

## Русский

### Что это

DXMod — менеджер модов для Skyrim SE / AE от DoryX. Он открывает готовую сборку Mod Organizer 2 без конвертации и подключает моды через ту же виртуальную папку (usvfs), что и MO2, поэтому папка игры остаётся чистой. Можно начать и с пустой сборки. Сверх обычного менеджера в нём есть проверка сборки перед запуском, откат на любой момент, поиск мода-виновника вылета, лечение сейвов и наглядные конфликты.

Программа **бесплатная** и с открытым исходным кодом (GPL-3.0).

### Главные возможности

- **Сборки MO2 как есть**: профили, моды, разделители, Overwrite, Stock Game, Root Builder. Сборку на 3 600+ модов DXMod открывает за доли секунды.
- **Умная сортировка**: LOOT встроен в программу, а для порядка модов есть свои правила. Три режима — «Авто», «Подсказки» с объяснением каждого перемещения и «Ручной»; замки, предпросмотр, откат.
- **Предполётная проверка** перед запуском: версия SKSE, пропавшие DLL и мастера, лимит слотов, битые строки SPID / KID / BOS, LE-меши и анимации, устаревший вывод Pandora / BodySlide / DynDOLOD. У многих ошибок есть кнопка «исправить».
- **Машина времени**: снимок сборки при каждом изменении и откат «на вчера, когда всё работало».
- **Охотник на вылеты** и **разбор вылета**: связь вылета с последними изменениями, поиск виновника половинным делением, объяснение лога простыми словами (офлайн, 37 типов вылетов).
- **Доктор сейвов**: скрипты, потоки, рост размера, очистка как в ReSaver.
- **Конфликты наглядно**: итоговая папка Data с источником каждого файла, сравнение текстур шторкой, 3D-просмотр мешей, **карта мира конфликтов**.
- **Примерочная**: игра запускается с новым модом, а ваш профиль не меняется.
- **Установка**: 7z / zip / rar, FOMOD и BAIN; помощник установки с подсказками; «Стартовый пакет» базовых модов под вашу версию игры.
- **Рецепты и коллекции Nexus**: экспорт своей сборки рецептом, установка чужих рецептов и коллекций Nexus в новый профиль, сверка с автором.
- **Склад без дублей** (жёсткие ссылки), **редактор INI**, **BSA / BA2**, **карта клавиш**, **Русификатор**, **умные патчи**, встроенный запуск xEdit, BodySlide, Pandora, DynDOLOD, Synthesis.

Полный список — в [docs/features.md](docs/features.md) *(путь в чистом репозитории)*.

### Снимки

| | |
|---|---|
| ![Моды](docs/screenshots/01-mods.png) | ![Данные и конфликты](docs/screenshots/03-data-conflicts.png) |
| ![Машина времени](docs/screenshots/04-time-machine.png) | ![Предполётная проверка](docs/screenshots/06-preflight.png) |
| ![Охотник на вылеты](docs/screenshots/05-crash-hunter.png) | ![Доктор сейвов](docs/screenshots/07-save-doctor.png) |
| ![Карта мира конфликтов](docs/screenshots/08-world-map.png) | ![Коллекции Nexus](docs/screenshots/09-nexus-collections.png) |

Снимки сделаны на демо-данных окна, а не на настоящей сборке.

### Требования

- Windows 10 / 11, 64-бит. Права администратора не нужны.
- Microsoft Edge WebView2 Runtime: в Windows 11 он уже есть, в Windows 10 обычно стоит вместе с Edge. Если его нет, установщик скажет об этом и даст ссылку.
- Skyrim Special Edition / Anniversary Edition (`SkyrimSE.exe`). Вживую проверено на Steam; GOG поддерживается в коде, но вживую не проверялся. Skyrim VR и LE не поддерживаются.
- Сборка Mod Organizer 2 или новая пустая сборка, которую создаст DXMod.
- SKSE нужен для DLL-модов; «Стартовый пакет» поставит его сам.
- Около 41 МБ под программу плюс запас под настройки и кэш окна.
- Интернет и ключ API Nexus — только для загрузок, обновлений и функций, связанных с Nexus. Автоматическое скачивание без нажатий работает только с Nexus Premium (это ограничение Nexus).

Подробно — [docs/requirements.md](docs/requirements.md) *(путь в чистом репозитории)*.

### Установка

1. Скачайте `DXMod-Setup-0.1.0.exe` (≈ 28,6 МБ) со [страницы выпуска на GitHub](https://github.com/Dorogix/DXMod/releases/latest) или с [Nexus Mods](https://www.nexusmods.com/skyrimspecialedition/mods/202963).
2. Запустите. У программы пока нет цифровой подписи, поэтому Windows SmartScreen может показать «Windows защитила ваш компьютер» / «Неизвестный издатель». Нажмите **«Подробнее» → «Выполнить в любом случае»**.
3. Выберите папку. По умолчанию это `D:\Program Files\DXMod`, если в компьютере есть диск D:, иначе `%LOCALAPPDATA%\Programs\DXMod`. Настройки и кэш окна хранятся рядом с программой, в `dxmod-data`.
4. Отметьте ярлыки и нажмите «Установить».

**Обновление** — запустите новый установщик: он найдёт прежнюю установку и обновит её в той же папке, настройки сохранятся.

**Удаление** — «Параметры» → «Приложения» (или «Панель управления» → «Программы и компоненты») → DXMod → «Удалить». Можно также запустить `Удалить DXMod.exe` в папке программы. Удаляются только файлы самой программы, её ярлыки и запись в Windows. **Ваши сборки и моды не трогаются никогда.** Сохранить ли настройки (`dxmod-data`), удаление спросит отдельно.

### Сборка из исходников

Нужны:
- Windows 10 / 11 x64;
- Rust stable с MSVC (edition 2024; автор собирал Rust 1.100), Visual Studio Build Tools (MSVC + Windows SDK);
- Node.js с npm;
- Python 3.8+;
- Git Bash.

```bash
# 1. Зависимости окна
cd app && npm ci && cd ..

# 2. usvfs 0.5.6.1 — четыре файла в vendor/usvfs/0.5.6.1/
#    (в архив исходников и в репозиторий не входят: откуда их взять и контрольные суммы — vendor/usvfs/README.md)

# 3. Папка выпуска dist-release/DXMod/ и архив исходников DXMod-<версия>-src.zip
bash tools/package-release.sh

# 4. Установщик dist-release/DXMod-Setup-<версия>.exe
bash tools/package-setup.sh
```

Скрипты вызывают `tools/dev.cmd`. Он настраивает переносной набор MSVC и Rust автора (`D:\Dev\Toolchains`). Если ваш набор стоит в другом месте, поправьте пути в `tools/dev.cmd` или замените его вызов на свой.

Для разработки окна без ядра: `cd app && npx vite` — откроется демо-режим с вымышленными данными.

### Лицензия

- **DXMod** (`DXMod.exe`, `doryx-launch.exe`, установщик) распространяется по **GNU GPL версии 3 или более поздней** (GPL-3.0-or-later), см. [LICENSE](LICENSE). Программа поставляется без каких-либо гарантий.
- **`doryx-unrar.exe`** — отдельная программа распаковки RAR. Её собственный код распространяется по лицензии **MIT**, а входящая в неё библиотека UnRAR — по лицензии UnRAR. Лицензия UnRAR несовместима с GPL при связывании, поэтому `DXMod.exe` не содержит кода UnRAR и только запускает `doryx-unrar.exe` отдельным процессом (так же MO2 держит распаковщик в отдельном `7z.dll`).
- **usvfs 0.5.6.1** (ModOrganizer2/usvfs) — GPL-3.0.
- Все сторонние компоненты, их версии, лицензии и уведомления об авторских правах перечислены в `THIRD-PARTY.txt` рядом с программой.
- Исходный код каждой версии выкладывается рядом с установщиком: `DXMod-<версия>-src.zip`.

DXMod не связан с Bethesda, Nexus Mods, командой Mod Organizer 2 и LOOT. Названия их продуктов используются только для описания совместимости.

### Поддержать автора

DXMod бесплатен для всех. Если программа вам помогла и хочется поддержать её развитие, оформите подписку на Boosty: **https://boosty.to/doryx**. Подписка — добровольная поддержка, а не плата за программу: без неё не закрывается ни одна функция.

Автор на GitHub: https://github.com/Dorogix

---

## English

**DXMod** is a free mod manager for **Skyrim Special Edition / Anniversary Edition** by DoryX. It opens an existing **Mod Organizer 2** instance as is: profiles, separators, Overwrite, Stock Game and Root Builder. It runs the game through the same virtual file system as MO2 (usvfs), so the game folder stays clean. It can also create a new empty instance. The interface is in Russian.

**Highlights**
- Built-in LOOT plus rules for the mod order. Auto / Suggestions / Manual modes with an explanation for each move, locks, preview and undo.
- Preflight check before launch: SKSE vs game version, missing DLLs and masters, plugin slots, broken SPID / KID / BOS lines, LE meshes and animations, outdated Pandora / BodySlide / DynDOLOD output.
- Time Machine: a snapshot on every change, roll back to the last working state.
- Crash hunter: links crashes to recent changes and narrows down the culprit by halving. Offline crash-log explanations for 37 known crash types.
- Save doctor: script instances, threads, size growth, cleaning like ReSaver.
- Visual conflicts: the virtual Data folder, a texture slider and 3D mesh preview, a world map of lost edits.
- Try-on: play with a new mod without changing your profile.
- Installer for 7z / zip / rar, FOMOD and BAIN with hints; a starter pack of essential mods for your game version.
- Recipes and Nexus collections: export your build, install recipes and collections into a new profile.
- Hard-link dedup store, INI editor, BSA / BA2 browser, key map, Russian translation finder, smart patches, xEdit / BodySlide / Pandora / DynDOLOD / Synthesis integration.

**Requirements:**
- Windows 10 / 11 x64, no administrator rights needed.
- WebView2 Runtime (built into Windows 11). No Visual C++ runtime needed.
- Skyrim SE / AE (`SkyrimSE.exe`). Steam is tested; GOG is supported in code but untested. VR and LE are not supported.
- A Nexus API key for downloads. Fully automatic downloads need Nexus Premium (a Nexus rule).

**Install:** download `DXMod-Setup-0.1.0.exe` from [GitHub releases](https://github.com/Dorogix/DXMod/releases/latest) or [Nexus Mods](https://www.nexusmods.com/skyrimspecialedition/mods/202963) and run it. The exe is not code-signed yet, so SmartScreen may warn: click "More info" → "Run anyway". The default folder is `D:\Program Files\DXMod` (or `%LOCALAPPDATA%\Programs\DXMod`). To uninstall, use Settings → Apps; your game builds and mods are never touched.

**Build from source:** Rust (MSVC), Node.js, Python 3.8+, Git Bash. Put usvfs 0.5.6.1 into `vendor/usvfs/0.5.6.1/` (see `vendor/usvfs/README.md`), then run `bash tools/package-release.sh` and `bash tools/package-setup.sh`.

**License:** GPL-3.0-or-later. `doryx-unrar.exe` is a separate program: its own code is under MIT and it contains the UnRAR library under the UnRAR license. Third-party notices are in `THIRD-PARTY.txt`.

**Support:** DXMod is free for everyone. If you want to support the author: https://boosty.to/doryx (voluntary; no feature is locked).
