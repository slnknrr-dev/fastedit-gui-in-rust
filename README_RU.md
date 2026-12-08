# fast

[English](README.md) · **Русский** · [ქართული](README_KA.md)

Редактор текста, кода и бинарных файлов для Windows: открывается как
Блокнот, а работает как файловая панель IDE. Один нативный исполняемый
файл — Win32, Direct2D и DirectWrite, ничего не нужно устанавливать,
файлы в сотни мегабайт.

![fast с деревом файлов, цветами git и подсветкой Rust](docs/screenshots/editor.png)

## Почему fast

- **Мгновенно.** Нативное окно, без рантайма и без Electron. Файл на 300 МБ
  открывается примерно за полсекунды.
- **Привычки Блокнота.** Ctrl+N, Ctrl+S, поиск и замена, переход к строке,
  печать; кодировка и концы строк файла остаются такими, какими были. File → Restart as
  Administrator открывает окно заново с правами администратора, со всеми
  вкладками и несохранёнными правками.
- **Больше Блокнота, когда нужно.** Вкладки, дерево файлов со статусом git,
  разделённый вид, предпросмотр Markdown, hex-редактор, архивы как папки.
- **И без окна.** `fast check`, `fast parse` и `fast convert` отвечают
  прямо в консоли.

## Что умеет

### Код

Подсветка C и C++ всех стандартов (с препроцессором), Rust, Go, Zig,
JavaScript, TypeScript, HTML, XML, CSS, JSON, YAML, TOML, INI, Markdown,
Makefile, sh, PowerShell, bat/cmd, .gitignore и nginx mime.types. Скрипт
без расширения узнаётся по первой строке. Номера строк, текущая строка,
перенос, отмена и повтор, вкладки.

### Markdown

![Предпросмотр Markdown с таблицей и списком задач](docs/screenshots/markdown.png)

Ctrl+Shift+M: заголовки, списки, списки задач, таблицы, код, цитаты, ссылки
и сноски. Ctrl+\ делит окно на два вида одного документа.

### Светлая и тёмная

![Светлая тема](docs/screenshots/light.png)

Системная, светлая или тёмная тема; свои цвета редактора и шрифт; в
Windows 11 — ещё и цвет заголовка и рамки окна.

### Hex

![PNG-файл в hex-редакторе, части подкрашены](docs/screenshots/hex.png)

Бинарные файлы сами открываются в hex-редакторе: правка, вставка и удаление
байтов в файлах любого размера. Заголовки, секции и таблицы exe, dll, ELF,
PNG и ZIP подкрашены.

### Дерево файлов и архивы

![Файл внутри ZIP-архива, открытый из дерева](docs/screenshots/archive.png)

Ctrl+B или «Файл → Открыть папку»: дерево открывается в git-репозитории
файла, раскрашивает файлы по статусу git, приглушает игнорируемые и
фильтрует по дате. ZIP и tar открываются как папки: файл внутри открывается
во вкладке, а Ctrl+S записывает его обратно в архив. «Сохранить как» умеет
сразу положить документ в новый архив.

### В консоли

![fast check, fast parse и fast convert в cmd](docs/screenshots/cli.png)

```powershell
fast check build.rs package.json logo.png     # что это за файлы и какие в них проблемы
fast parse package.json "scripts>build"       # значение по пути
fast parse page.html "div.item > a@href"      # элементы по CSS-селектору
fast convert Cargo.toml --to json             # json, yaml, toml, xml
fast convert README.md --to html -o README.html
fast convert notes.txt --encoding utf-8 --eol lf -o notes.txt
```

`check` определяет бинарные файлы по сигнатуре (размер картинки,
повреждённые фрагменты PNG, архитектура exe), а текстовые — по кодировке,
концам строк и языку; JSON, TOML, YAML и XML разбираются полностью, код
проходит лексическую проверку. `verify` отличает официальный выпуск от
изменённого. Коды возврата: 0 — готово, 1 — найдены проблемы или ничего
не совпало, 2 — ошибка.

## Две программы

| | `fastw.exe` | `fast.exe` |
|---|---|---|
| Что это | Окно. Работает само по себе. | Консоль. Нужен `fastw.exe`. |
| `fast ФАЙЛ` | Редактор | Открывает редактор, консоль сразу свободна |
| `fast convert ФАЙЛ` | Окно: форма для недостающего, прогресс, результат (Копировать, Сохранить как, Показать в папке) | Выполняется здесь и ждёт: данные — в стандартный вывод, сообщения — в поток ошибок, код возврата — команды |
| Из проводника, ярлыка, контекстного меню | Окна | Передаёт работу `fastw.exe` без окна консоли (Windows 11 24H2 и новее) |

У `fast.exe` нет своих команд: он берёт `fastw.exe` рядом с собой или
первый в `PATH` и сначала проверяет его, не запуская.
`fast --wait ФАЙЛ` возвращается, когда окно закрыто, поэтому работает
`git config --global core.editor "fast --wait"`. Недостающий файл или
формат спрашивается: в окне всегда, в консоли — только если за терминалом
человек, в скрипте — никогда.

## Под себя

| Имя | Поведение |
|-----|-----------|
| `fast` | Простой редактор, один документ в окне (вкладки: View → Tabs или `--enable-tabs`). Не читает настроек, ничего не сохраняет. |
| `fcode` | fast + вкладки + дерево файлов + подсветка |
| `fnote` | Заметки: документы CherryTree (KeePass — в fast Pro) |
| `fcalc` | Калькулятор в тексте (fast Pro) |
| `slow` | Читает `%APPDATA%\fast\config.toml` |

Нужный режим выбирается копией или переименованием любой из двух программ
(`fastw.exe` под именем `fnote.exe` — окно заметок; `fast.exe` под тем же
именем — то же из консоли). Остальное задают опции, переменные окружения и
файлы `.fastrc` (рядом с программой, в папке профиля, в текущей папке):
`--theme dark`,
`--font "Cascadia Mono:11"`, `--enable-ИМЯ` и `--disable-ИМЯ` для видов и
функций, `--disable-gpu` — рисовать силами процессора. Полный список —
`fast --help`.

## Издания

| | fast Community | fast Pro |
|---|:---:|:---:|
| Текст, код, hex, Markdown, вкладки, разделённый вид | ✓ | ✓ |
| Дерево файлов с git, архивы ZIP и tar | ✓ | ✓ |
| `fast check`, `parse`, `convert`, `verify` | ✓ | ✓ |
| Заметки: документы CherryTree (.ctd, .ctb, .ctz, .ctx) | ✓ | ✓ |
| Заметки: базы KeePass (.kdbx) | | ✓ |
| 7z, RAR и другие архивы (через 7-Zip, WinRAR) | | ✓ |
| Калькулятор в тексте: суммы, валюты, даты | | ✓ |
| Редактор картинок: ICO и PNG; конвертация картинок | | ✓ |
| Машина времени git: история файла, возврат версии | | ✓ |
| Экспорт в один файл Markdown или HTML | | ✓ |
| Лицензия | AGPL-3.0-or-later | коммерческая, 30 дней пробно |

Этот репозиторий — **fast Community**, свободная программа под лицензией
GNU Affero General Public License v3.0 или новее ([LICENSE](LICENSE)). В fast
Community пункты Pro есть в меню и подсказывают, где их взять.

## Сборка

Rust 1.85 или новее, Windows 10 или новее.

- **MSVC** (цель по умолчанию): Visual Studio Build Tools с C++.
- **GNU**: тулчейн `x86_64-pc-windows-gnu` и полный MinGW-w64 (binutils с
  `as` и `dlltool`, например WinLibs) в `PATH`:

  ```powershell
  cargo +stable-x86_64-pc-windows-gnu build --release
  ```

Сборка даёт `target\release\fastw.exe` и `fast.exe`.
Тесты: `cargo test --workspace`. Как помочь проекту: [CONTRIBUTING.md](CONTRIBUTING.md).

### Выпуски и сборка secure

Каждый выпуск — два архива, в каждом `fastw.exe`, `fast.exe`, `SHA256SUMS`
и его подпись:

- `fast-win32-x64.zip` — обычная сборка;
- `fast-win32-x64-secure.zip`: `fast.exe` запускает только официально
  подписанный `fastw.exe`; другие программы (git) — только с верной
  подписью Authenticode или из системной папки; `.fastrc` из текущей папки
  не читается; ничего из сети.

`fast verify fast-win32-x64.zip` проверяет скачанное. Вариант secure
собирается так: `cargo build --release --features fast/secure,fast-cli/secure`;
самостоятельная сборка — своя, а `FAST_RELEASE_KEY` (открытый ключ, 64
шестнадцатеричные цифры, при сборке) учит её доверять вашим подписям
([tools/release.ps1](tools/release.ps1), `fast-sign`).

## Для разработчиков

Как устроен и как тестируется fast, с цифрами и ловушками:

- [TEXTEDITOR_RUST_RU_RND.md](https://github.com/slnknrr-dev/fastedit-gui-in-rust/blob/main/TEXTEDITOR_RUST_RU_RND.md): устройство и решения
  (Win32 на Rust, хранение текста, отрисовка, выводы про GPU, издания, архивы)
- [TEXTEDITOR_RUST_RU_XP.md](https://github.com/slnknrr-dev/fastedit-gui-in-rust/blob/main/TEXTEDITOR_RUST_RU_XP.md): опыт: тулчейны,
  ловушки Win32, что окупилось
- [TEXTEDITOR_QA_RU_RND.md](https://github.com/slnknrr-dev/fastedit-gui-in-rust/blob/main/TEXTEDITOR_QA_RU_RND.md): как тестируется: тесты
  против модели, совместимость с настоящими программами, UI-сценарии без
  фреймворка, замеры
- [TEXTEDITOR_QA_RU_XP.md](https://github.com/slnknrr-dev/fastedit-gui-in-rust/blob/main/TEXTEDITOR_QA_RU_XP.md): уроки тестирования

---

Юрий Слинкин · [slnknrr.xyz](https://slnknrr.xyz)
