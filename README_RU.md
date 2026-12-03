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
  печать; кодировка и концы строк файла остаются такими, какими были.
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
проходит лексическую проверку. Коды возврата: 0 — готово, 1 — найдены
проблемы или ничего не совпало, 2 — ошибка.

Положите `fastc.exe` рядом с `fast.exe` под именем `fast.com`: тогда
`fast …` в cmd или PowerShell выполняется в консоли и консоль его ждёт, а
`fast ФАЙЛ` по-прежнему открывает окно.

## Под себя

| Имя исполняемого файла | Поведение |
|------------------------|-----------|
| `fast` | Простой редактор. Не читает настроек, ничего не сохраняет. |
| `fcode` | fast + дерево файлов + подсветка |
| `fnote` | Режим заметок |
| `slow` | Читает `%APPDATA%\fast\config.toml` |

Нужный режим выбирается копией или переименованием `fast.exe`. Остальное
задают опции, переменные окружения и файлы `.fastrc` (рядом с fast.exe, в
папке профиля, в текущей папке): `--theme dark`,
`--font "Cascadia Mono:11"`, `--enable-ИМЯ` и `--disable-ИМЯ` для видов и
функций, `--disable-gpu` — рисовать силами процессора. Полный список —
`fast --help`.

## Издания

| | fast Community | fast Pro |
|---|:---:|:---:|
| Текст, код, hex, Markdown, вкладки, разделённый вид | ✓ | ✓ |
| Дерево файлов с git, архивы ZIP и tar | ✓ | ✓ |
| `fast check`, `parse`, `convert` | ✓ | ✓ |
| 7z, RAR и другие архивы (через 7-Zip, WinRAR) | | ✓ |
| Калькулятор в тексте: суммы, валюты, даты | | ✓ |
| Заметки: базы KeePass, документы CherryTree | | ✓ |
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

Сборка даёт `target\release\fast.exe` и `fastc.exe`.
Тесты: `cargo test --workspace`. Как помочь проекту: [CONTRIBUTING.md](CONTRIBUTING.md).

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
