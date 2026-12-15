# 第三者ソフトウェアのライセンス

Abstrack が直接依存している第三者ソフトウェアの一覧です。間接依存を含む完全な一覧とライセンス全文は [licenses/THIRD-PARTY-NOTICES-windows.txt](licenses/THIRD-PARTY-NOTICES-windows.txt)（Windows x64 向けビルド）にあり、インストーラーにも同梱されます。

各パッケージのバージョンは `Cargo.lock` を参照してください。

## アプリに含まれるパッケージ

| パッケージ | 用途 | ライセンス |
|---|---|---|
| [GPUI](https://github.com/zed-industries/gpui)（`gpui`、`gpui_platform`） | ウィンドウ、描画、文字組み、入力 | Apache-2.0 |
| [lopdf](https://github.com/J-F-Liu/lopdf) | PDFの解析 | MIT |
| [pdfium-render](https://github.com/ajrcarey/pdfium-render) | PDFium のバインディング | MIT OR Apache-2.0 |
| [serde](https://github.com/serde-rs/serde)、[serde_json](https://github.com/serde-rs/json) | 設定ファイルの読み書き | MIT OR Apache-2.0 |
| [flate2](https://github.com/rust-lang/flate2-rs) | ページ画像の圧縮 | MIT OR Apache-2.0 |
| [zlib-rs](https://github.com/trifectatechfoundation/zlib-rs) | flate2 のバックエンド | Zlib |
| [rfd](https://github.com/PolyMeilex/rfd) | ファイルダイアログと確認ダイアログ | MIT |
| [image](https://github.com/image-rs/image) | ページ画像の受け渡し | MIT OR Apache-2.0 |
| [futures](https://github.com/rust-lang/futures-rs) | 非同期処理 | MIT OR Apache-2.0 |
| [raw-window-handle](https://github.com/rust-windowing/raw-window-handle) | ウィンドウハンドルの取得 | MIT OR Apache-2.0 OR Zlib |
| [unicode-segmentation](https://github.com/unicode-rs/unicode-segmentation) | 入力欄のカーソル移動 | MIT OR Apache-2.0 |
| [unicode-normalization](https://github.com/unicode-rs/unicode-normalization) | 検索時の文字の正規化 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| [windows](https://github.com/microsoft/windows-rs) | Win32 API の呼び出し | MIT OR Apache-2.0 |

## 同梱するバイナリ

PDFium はリポジトリに含めていません。`cargo xtask fetch-pdfium` が [bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries) の `chromium/8125` ビルドを `vendor/pdfium/` にダウンロードします。

PDFium と、PDFium に含まれるライブラリのライセンスは、ダウンロードしたフォルダに入っています。インストーラーには、これらが `licenses/pdfium/` として同梱されます。

## インストーラーに含まれるもの

Windows のインストーラーは NSIS で作るため、インストーラーとアンインストーラーには次のソフトウェアが入ります。

| パッケージ | 用途 | ライセンス |
|---|---|---|
| [NSIS](https://nsis.sourceforge.io/) | インストーラーとアンインストーラーの本体、プラグイン | Zlib（LZMA 圧縮モジュールは CPL-1.0） |

## ソースコードの入手先

NSIS の LZMA 圧縮モジュール（CPL-1.0）は、変更せずに使っています。使っている版のソースコードの URL は、`licenses/THIRD-PARTY-NOTICES-windows.txt` の冒頭にあります。

## 開発時のみ使用

配布物には含まれません。sha2（`xtask` がダウンロードしたファイルの照合に使う）、embed-resource（アイコンの埋め込み）、qpdf、リリースのビルドに使う `actions/checkout`。
