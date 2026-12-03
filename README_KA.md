# fast

[English](README.md) · [Русский](README_RU.md) · **ქართული**

ტექსტის, კოდისა და ბინარული ფაილების რედაქტორი Windows-ისთვის: იხსნება
როგორც Notepad, მუშაობს როგორც IDE-ის ფაილების პანელი. ერთი ნატიური
შესრულებადი ფაილი — Win32, Direct2D და DirectWrite, არაფრის დაყენება არ
სჭირდება, ასობით მეგაბაიტიანი ფაილებიც კი.

![fast ფაილების ხით, git-ის ფერებით და Rust-ის შეფერადებით](docs/screenshots/editor.png)

## რატომ fast

- **მყისიერად.** ნატიური ფანჯარა, runtime-ისა და Electron-ის გარეშე.
  300 მბ ფაილი დაახლოებით ნახევარ წამში იხსნება.
- **Notepad-ის ჩვევები.** Ctrl+N, Ctrl+S, ძებნა და ჩანაცვლება, ხაზზე
  გადასვლა, ბეჭდვა; ფაილის კოდირება და ხაზის დაბოლოებები უცვლელი რჩება.
- **Notepad-ზე მეტი, როცა გჭირდება.** ჩანართები, ფაილების ხე git-ის
  სტატუსით, გაყოფილი ხედი, Markdown-ის წინასწარი ნახვა, hex-რედაქტორი,
  არქივები როგორც საქაღალდეები.
- **ფანჯრის გარეშეც.** `fast check`, `fast parse` და `fast convert`
  პასუხობენ პირდაპირ კონსოლში.

## რას აკეთებს

### კოდი

შეფერადება C-სა და C++-ისთვის ყველა სტანდარტით (პრეპროცესორით), Rust,
Go, Zig, JavaScript, TypeScript, HTML, XML, CSS, JSON, YAML, TOML, INI,
Markdown, Makefile, sh, PowerShell, bat/cmd, .gitignore და nginx
mime.types. გაფართოების გარეშე სკრიპტი პირველი ხაზით ამოიცნობა. ხაზების
ნომრები, მიმდინარე ხაზი, გადატანა, გაუქმება და გამეორება, ჩანართები.

### Markdown

![Markdown-ის წინასწარი ნახვა ცხრილითა და დავალებების სიით](docs/screenshots/markdown.png)

Ctrl+Shift+M: სათაურები, სიები, დავალებების სიები, ცხრილები, კოდი,
ციტატები, ბმულები და სქოლიოები. Ctrl+\ ფანჯარას ერთი დოკუმენტის ორ ხედად
ყოფს.

### ნათელი და მუქი

![ნათელი თემა](docs/screenshots/light.png)

სისტემური, ნათელი ან მუქი თემა; რედაქტორის საკუთარი ფერები და შრიფტი;
Windows 11-ზე — ფანჯრის სათაურისა და ჩარჩოს ფერიც.

### Hex

![PNG ფაილი hex-რედაქტორში, ნაწილები შეფერადებულია](docs/screenshots/hex.png)

ბინარული ფაილები თავისით იხსნება hex-რედაქტორში: ბაიტების შესწორება,
ჩასმა და წაშლა ნებისმიერი ზომის ფაილში. exe, dll, ELF, PNG და ZIP
ფაილების სათაურები, სექციები და ცხრილები შეფერადებულია.

### ფაილების ხე და არქივები

![ZIP არქივის შიგნით არსებული ფაილი, ხიდან გახსნილი](docs/screenshots/archive.png)

Ctrl+B ან „ფაილი → საქაღალდის გახსნა": ხე იხსნება ფაილის git-საცავში,
ფაილებს git-ის სტატუსის მიხედვით აფერადებს, იგნორირებულებს ანაცრისფერებს
და თარიღით ფილტრავს. ZIP და tar არქივები საქაღალდეებივით იხსნება:
შიგნით არსებული ფაილი ჩანართში იხსნება, Ctrl+S კი მას არქივში აბრუნებს.
„შენახვა როგორც“ დოკუმენტს პირდაპირ ახალ არქივშიც ჩადებს.

### კონსოლში

![fast check, fast parse და fast convert cmd-ში](docs/screenshots/cli.png)

```powershell
fast check build.rs package.json logo.png     # რა ფაილებია და რა პრობლემები აქვთ
fast parse package.json "scripts>build"       # მნიშვნელობა გზით
fast parse page.html "div.item > a@href"      # ელემენტები CSS-სელექტორით
fast convert Cargo.toml --to json             # json, yaml, toml, xml
fast convert README.md --to html -o README.html
fast convert notes.txt --encoding utf-8 --eol lf -o notes.txt
```

`check` ბინარულ ფაილებს ხელმოწერით ამოიცნობს (სურათის ზომა, PNG-ის
დაზიანებული ნაწილები, exe-ს არქიტექტურა), ტექსტურს კი — კოდირებით, ხაზის
დაბოლოებებით და ენით; JSON, TOML, YAML და XML სრულად იშლება, კოდი
ლექსიკურ შემოწმებას გადის. დაბრუნების კოდები: 0 — მზადაა, 1 — ნაპოვნია
პრობლემები ან არაფერი დაემთხვა, 2 — შეცდომა.

`fastc.exe` დადეთ `fast.exe`-ის გვერდით `fast.com` სახელით: მაშინ
`fast …` cmd-ში ან PowerShell-ში კონსოლში სრულდება და კონსოლი ელოდება,
`fast ფაილი` კი ისევ ფანჯარას ხსნის.

## თქვენებურად

| შესრულებადი ფაილის სახელი | ქცევა |
|---------------------------|-------|
| `fast` | უბრალო რედაქტორი. პარამეტრებს არ კითხულობს, არაფერს ინახავს. |
| `fcode` | fast + ფაილების ხე + შეფერადება |
| `fnote` | ჩანაწერების რეჟიმი |
| `slow` | კითხულობს `%APPDATA%\fast\config.toml`-ს |

რეჟიმი `fast.exe`-ის ასლით ან გადარქმევით აირჩევა. დანარჩენს ადგენს
ოფციები, გარემოს ცვლადები და `.fastrc` ფაილები (fast.exe-ის გვერდით,
პროფილის საქაღალდეში, მიმდინარე საქაღალდეში): `--theme dark`,
`--font "Cascadia Mono:11"`, `--enable-სახელი` და `--disable-სახელი`
ხედებისა და ფუნქციებისთვის, `--disable-gpu` — პროცესორით ხატვა. სრული
სია — `fast --help`.

## გამოცემები

| | fast Community | fast Pro |
|---|:---:|:---:|
| ტექსტი, კოდი, hex, Markdown, ჩანართები, გაყოფილი ხედი | ✓ | ✓ |
| ფაილების ხე git-ით, ZIP და tar არქივები | ✓ | ✓ |
| `fast check`, `parse`, `convert` | ✓ | ✓ |
| 7z, RAR და სხვა არქივები (7-Zip-ით, WinRAR-ით) | | ✓ |
| კალკულატორი ტექსტში: ჯამები, ვალუტები, თარიღები | | ✓ |
| ჩანაწერები: KeePass-ის ბაზები, CherryTree-ის დოკუმენტები | | ✓ |
| სურათების რედაქტორი: ICO და PNG; სურათების კონვერტაცია | | ✓ |
| git-ის დროის მანქანა: ფაილის ისტორია, ვერსიის აღდგენა | | ✓ |
| ექსპორტი ერთ Markdown ან HTML ფაილად | | ✓ |
| ლიცენზია | AGPL-3.0-or-later | კომერციული, 30-დღიანი საცდელი |

ეს საცავი არის **fast Community** — თავისუფალი პროგრამა GNU Affero
General Public License v3.0 ან უფრო ახალი ვერსიის ლიცენზიით
([LICENSE](LICENSE)). fast Community-ში Pro-ს პუნქტები მენიუშია და
მიგითითებთ, სად იშოვოთ ისინი.

## აწყობა

Rust 1.85 ან უფრო ახალი, Windows 10 ან უფრო ახალი.

- **MSVC** (ნაგულისხმევი სამიზნე): Visual Studio Build Tools C++-ით.
- **GNU**: `x86_64-pc-windows-gnu` ხელსაწყოების ნაკრები და სრული
  MinGW-w64 (binutils `as`-ით და `dlltool`-ით, მაგალითად WinLibs)
  `PATH`-ში:

  ```powershell
  cargo +stable-x86_64-pc-windows-gnu build --release
  ```

აწყობა ქმნის `target\release\fast.exe`-სა და `fastc.exe`-ს.
ტესტები: `cargo test --workspace`. როგორ დავეხმაროთ: [CONTRIBUTING.md](CONTRIBUTING.md).

## დეველოპერებისთვის

როგორ არის აგებული და როგორ ტესტირდება fast, ციფრებითა და ხაფანგებით:

- [TEXTEDITOR_RUST_KA_RND.md](https://github.com/slnknrr-dev/fastedit-gui-in-rust/blob/main/TEXTEDITOR_RUST_KA_RND.md): აგებულება და
  გადაწყვეტილებები (Win32 Rust-ზე, ტექსტის შენახვა, ხატვა, დასკვნები GPU-ზე,
  გამოცემები, არქივები)
- [TEXTEDITOR_RUST_KA_XP.md](https://github.com/slnknrr-dev/fastedit-gui-in-rust/blob/main/TEXTEDITOR_RUST_KA_XP.md): გამოცდილება:
  ხელსაწყოები, Win32-ის ხაფანგები, რამ გაამართლა
- [TEXTEDITOR_QA_KA_RND.md](https://github.com/slnknrr-dev/fastedit-gui-in-rust/blob/main/TEXTEDITOR_QA_KA_RND.md): როგორ ტესტირდება:
  ტესტები მოდელთან, თავსებადობა ნამდვილ პროგრამებთან, UI-სცენარები
  ფრეიმვორკის გარეშე, გაზომვები
- [TEXTEDITOR_QA_KA_XP.md](https://github.com/slnknrr-dev/fastedit-gui-in-rust/blob/main/TEXTEDITOR_QA_KA_XP.md): ტესტირების გაკვეთილები

---

იური სლინკინი · [slnknrr.xyz](https://slnknrr.xyz)
