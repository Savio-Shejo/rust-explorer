# Rust Explorer

A Windows 11 file manager built in Rust. It reads folders with Rust's standard library and displays them in a virtual Win32 list view. The app runs alongside Windows Explorer.

## Build and run

[Download Rust Explorer for Windows x64](https://github.com/Savio-Shejo/rust-explorer/releases/latest/download/rust_explorer.exe) or build from source.

Install stable Rust with the x86_64-pc-windows-msvc toolchain, Visual Studio C++ Build Tools, and the Windows SDK. The build uses the SDK resource compiler for the app icon.

```powershell
cargo build --locked --release
.\target\release\rust_explorer.exe
```

Pass a folder path as the first argument to open it directly. Optional flags include `--dark`, `--preview`, `--large`, and `--extra-large`. Launching the app leaves Windows folder associations unchanged.

## Using the app

- Double-click a video such as MP4, MOV, MKV or WebM to choose a player in the Windows app picker. Right-click and choose **Open in default app** to skip the picker.
- Double-click other files or pass a file path at launch to use the same opening behavior. Escape returns from the built-in viewer to the folder. Choose **Open in app** to use the Windows default application.
- Page Up and Page Down switch PDF pages, sheets, slides or data blocks. Use + and - to zoom, 0 to reset and the arrow keys to pan.
- The read-only viewer displays common images, PDF pages via Windows, and cell values for XLSX, XLS, XLSB, XLSM, ODS, CSV and TSV. Spreadsheet formatting and charts are omitted. DOCX, PPTX and OpenDocument presentations and documents show extracted text. ZIP files show entry names.
- Other files open as text or hex in 64 KiB blocks. Size and decoding limits apply, including 64 MiB for workbooks and images and 16 MiB for delimited text. The viewer does not run programs or macros.

- Open and close tabs with Ctrl+T and Ctrl+W. Use Alt+Left, Alt+Right, or the mouse side buttons for folder history.
- Press Ctrl+F and enter part of a filename to search recursively. Escape exits search.
- Toggle the preview pane with Alt+P and dark mode with Ctrl+Shift+D.
- Press Ctrl+Shift+1 or Ctrl+Shift+2 for extra large or large thumbnails. Ctrl+Shift+6 returns to Details. Windows renders PDF first pages.
- Choose **Auto sort** to display folders first, followed by files grouped by type and sorted by name. Toggle it again to return to the previous order. This only changes the view.

## File operations and limitations

This project is experimental. Test with disposable files before using it for important data.

- Delete moves items to the app's own Trash under `%LOCALAPPDATA%\RustExplorer\Trash`. Right-click a trashed item to restore it. Moves and Trash require the same volume.
- Drag and drop copies files. Existing destinations are not overwritten. A failed multi-file operation can leave a partial copy.
- Network shows mapped drives. Enter a UNC path in the address bar to open another share.
- Search skips inaccessible folders and directory reparse points. Unsupported previews fall back to file details or generic icons.

## Tests

Run these commands from the repository root on Windows.

```powershell
cargo test --locked --release
cargo run --locked --release -- --smoke-test
```
