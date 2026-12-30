<p align="center"><img src=".github/wiz-mark.svg" width="96" height="96" alt=""></p>
<h1 align="center">ApiWiz</h1>
<p align="center">Send an HTTP request, read the response, and keep the calls you’ll want to run again.</p>

## Install

**[Download the universal installer for ApiWiz (.ewz)](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/ApiWiz-Setup.ewz)**

Windows, macOS and Linux, on x64 and ARM64.

Open the file with [ExeWiz](https://batchrouter.github.io/ExeWiz/). Choose Install for ApiWiz. You can also use a native download below. [Installer SHA-256 checksums](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/SHA256SUMS)


---

**Windows x64 · PowerShell with [Scoop](https://scoop.sh/)**

```powershell
scoop install https://raw.githubusercontent.com/BatchRouter/StartWiz/main/bucket/apiwiz.json
```

**macOS and Linux · Terminal**

```sh
installer=$(curl -q -fsSL --proto '=https' --proto-redir '=https' https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/install.sh) && [ -n "$installer" ] && sh -c "$installer" sh v0.3.4
```

The commands install v0.3.4 and verify the downloaded archives. The Windows location and shortcut below apply to the standalone installer.

<details>
<summary>Standalone Windows installer and app locations</summary>

Download and run the standalone Windows installer from a folder where you can save the script. [Read the installer](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/install.ps1).

```powershell
Invoke-WebRequest 'https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/install.ps1' -UseBasicParsing -OutFile install.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1 v0.3.4
```

The Windows installer uses `%LOCALAPPDATA%\ApiWiz` and creates a Start Menu shortcut. Linux and macOS put both commands in `${XDG_BIN_HOME:-$HOME/.local/bin}`. The macOS installer places `ApiWiz.app` in `~/Applications`. Add the CLI directory to `PATH` and run `awz --version` to verify the installation. Open the desktop app with `awz desktop`, its launcher, or the macOS app bundle. The Linux GUI needs OpenGL and an X11 or Wayland desktop session.

On Linux, the AppImage needs no installation or administrator rights. Make it executable with `chmod +x` and open it. Add `awz` arguments after the filename to use the command line. If your system has no FUSE, add `--appimage-extract-and-run` as the first argument. AppImage tools such as [AppManager](https://github.com/kem-a/AppManager) and [AppImageUpdate](https://github.com/AppImageCommunity/AppImageUpdate) can update it to the latest release.

</details>

### Downloads

| System | Installer | Without installing |
| --- | --- | --- |
| Every system, with [ExeWiz](https://github.com/BatchRouter/ExeWiz) | [ApiWiz-Setup.ewz](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/ApiWiz-Setup.ewz) |  |
| Windows x64 | [Setup](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/apiwiz-windows-x64-setup.exe) | [ZIP](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/apiwiz-0.3.4-x86_64-pc-windows-msvc.zip) |
| Windows ARM64 | [Setup](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/apiwiz-windows-arm64-setup.exe) | [ZIP](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/apiwiz-0.3.4-aarch64-pc-windows-msvc.zip) |
| macOS 11 or later | [Disk image](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/apiwiz-macos-universal.dmg), [Package](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/apiwiz-macos-universal.pkg) | [Apple silicon](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/apiwiz-0.3.4-aarch64-apple-darwin.tar.gz), [Intel](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/apiwiz-0.3.4-x86_64-apple-darwin.tar.gz) |
| Linux x64 | [DEB](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/apiwiz-linux-x64.deb), [RPM](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/apiwiz-linux-x64.rpm) | [AppImage](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/apiwiz-0.3.4-x86_64-unknown-linux-gnu.AppImage), [tar.gz](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/apiwiz-0.3.4-x86_64-unknown-linux-gnu.tar.gz) |
| Linux ARM64 | [DEB](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/apiwiz-linux-arm64.deb), [RPM](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/apiwiz-linux-arm64.rpm) | [AppImage](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/apiwiz-0.3.4-aarch64-unknown-linux-gnu.AppImage), [tar.gz](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/apiwiz-0.3.4-aarch64-unknown-linux-gnu.tar.gz) |

The Windows setup, DEB and RPM put ApiWiz in the app menu and `awz` on your `PATH`. On macOS every file has the app, and the package also puts the commands on your `PATH`. [SHA256SUMS](https://github.com/BatchRouter/ApiWiz/releases/download/v0.3.4/SHA256SUMS) lists the checksum of every file. The programs are not signed by Microsoft or Apple, so your system can warn when you open one. On Linux you need glibc 2.35 or later and OpenGL.

[Website](https://batchrouter.github.io/ApiWiz/) · [Downloads](https://github.com/BatchRouter/ApiWiz/releases) · [Docs](https://batchrouter.github.io/DocWiz/apiwiz/) · [Contribute](CONTRIBUTING.md)

![ApiWiz returning HTTP 200 and formatted JSON for a local health check](docs/assets/app-preview.png)

A GET request to a sample API.

## Quick start

Save a `status.json` file containing `{"ok":true}` in a scratch directory. From that directory, use Python 3 to start a local test server.

```sh
python -m http.server 8000 --bind 127.0.0.1
```

In a second terminal, send a GET request and read the status, headers, and body as JSON.

```sh
awz GET http://127.0.0.1:8000/status.json --json
```

Run `awz desktop` to build the same request and inspect the response in the app. Running `awz` by itself also opens the app. Existing scripts can keep using `apiwiz`, and `gui` still opens the desktop.

## Features

In builds with DesignWiz 0.9 or later, settings groups have borders by default. To hide them in ApiWiz and other compatible Wiz apps, turn off **Show settings borders** in [ShellWiz](https://batchrouter.github.io/ShellWiz/) under **Themes**.

The desktop app follows the palette selected in [ShellWiz](https://github.com/BatchRouter/ShellWiz) under **Personalization → Themes**. Changes apply while the app is open. Without a shared preference, or with **Use each app’s original colors** enabled, ApiWiz uses its own palette.

- Set the method, URL, query parameters, headers, and body. Use plain text, JSON, or a request body stored in a file.
- Read HTTP status, headers, and body. The CLI reports any received HTTP status, including 4xx or 5xx. Request failures and CLI usage errors use a nonzero exit status.
- Save reusable requests in JSON collections. Supply template variables with `--env`, or expose individual process variables with `--allow-env VAR`. For a direct request, bearer and Basic auth flags name the variables that provide credentials.
- Bound requests with a timeout and a maximum captured body size. TLS certificates are verified. Redirect responses are shown to the caller. The encoded URL, including query parameters, can be up to 64 KiB. Supply up to 1,024 headers with at most 32 MiB of names and expanded values in total.

The [ApiWiz guide](https://batchrouter.github.io/DocWiz/apiwiz/) covers request options, collection files, and environment variables.

## Research and benchmarks

With a local test server, the quick-start request and the same request run from a named collection both returned HTTP 200 and `{"ok":true}`. A request to a missing path returned HTTP 404. Run the test suite to verify request construction, response parsing, and collection handling on your platform.

## Build from source

Use Rust 1.92 or newer and your platform's native build tools. [BuildWiz](https://github.com/BatchRouter/BuildWiz/blob/main/scripts/app.py) lists the Mesa, X11, and Wayland packages used by the Ubuntu desktop build as `LINUX_BUILD`. Build and verify from this repository.

```sh
cargo build --locked --release
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

For a CLI-only binary, run `cargo build --locked --release --no-default-features`.

To see changes in the window while you write them, use [live mode](https://github.com/BatchRouter/CoreWiz/blob/dev/AI/instructions/live.md) from CoreWiz.

## The Wiz family

ApiWiz sends HTTP requests. [McpWiz](https://github.com/BatchRouter/McpWiz) connects MCP clients to the Wiz suite. Browse the [StartWiz catalog](https://batchrouter.github.io/StartWiz/) or build the tools with the [CoreWiz workspace](https://github.com/BatchRouter/CoreWiz).

## License

[Apache License 2.0](LICENSE).
