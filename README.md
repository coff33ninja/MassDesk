<div align="center">

<a href="https://jauzin23.github.io/MassDesk/">
  <img src="apps/website/public/brand/massdesk-logo-horizontal-card-white.svg" alt="MassDesk logo" width="470" />
</a>
<p align="center">
  <strong>(portable) Windows app for downloading and activating Microsoft products using MAS.</strong>
</p>

<p align="center">
  <a href="https://github.com/jauzin23/MassDesk/releases"><img src="https://img.shields.io/github/package-json/v/jauzin23/MassDesk?filename=apps/desktop/package.json&style=for-the-badge&logo=github&logoColor=white&label=Version&labelColor=111113&color=2563EB" alt="Version v0.2.0" height="30" /></a>
  <a href="https://github.com/jauzin23/MassDesk/commits/main"><img src="https://img.shields.io/github/last-commit/jauzin23/MassDesk?style=for-the-badge&logo=git&logoColor=white&label=Updated&labelColor=111113&color=2563EB" alt="Last Commit" height="30" /></a>
  <a href="https://v2.tauri.app/"><img src="https://img.shields.io/badge/Tauri-v2-1E293B?style=for-the-badge&logo=tauri&logoColor=24C8D8&labelColor=111113" alt="Built with Tauri" height="30" /></a>
  <a href="rust-toolchain.toml"><img src="https://img.shields.io/badge/Rust-1.92-1E293B?style=for-the-badge&logo=rust&logoColor=F97316&labelColor=111113" alt="Rust 1.92" height="30" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-2563EB?style=for-the-badge&logo=gnu&logoColor=white&labelColor=111113" alt="License GPL-3.0" height="30" /></a>
</p>

<br />

<img src="apps/website/public/showcase/massdesk-catalog-dark-en.png" alt="MassDesk catalog screen showing Office 365 and Office suites" width="860" />

</div>

If you're comfortable grabbing links from [massgrave.dev](https://massgrave.dev) and running PowerShell commands yourself, you can stick to Massgrave. This tool is not for you. I built MassDesk to make MAS and Microsoft tools more accessible to those who are uncomfortable with computers and terminals.

## Features

MassDesk pulls the Office catalog from Massgrave, allowing you to download the installers directly from the app. You can:

- Pause and resume downloads
- Choose which applications from the selected Office edition to install; the choices follow that edition's catalog, including its product ID and volume channel
- Automatically mount `.img` files, launch Microsoft's own setup and remove temporary files once installation finishes
- Use Microsoft's Office Deployment Tool for partial selections; the standard installer remains unchanged when all applications are selected
- Detect existing Office installations, even those installed outside MassDesk
- Manage Office (`Ohook`) and Windows (`HWID`) activation and check activation status without opening a terminal window

<div align="center">

<p align="center">
  <img src=".github/screenshots/massdesk-product-dark-en.png" alt="MassDesk product detail screen showing Office 2024 download options and included apps" width="860" />
  <br />
</p>

<p align="center">
  <img src=".github/screenshots/massdesk-downloads-dark-en.png" alt="MassDesk downloads queue showing an active download and a completed installer ready to run" width="860" />
  <br />
</p>

<p align="center">
  <img src=".github/screenshots/massdesk-activation-dark-en.png" alt="MassDesk activation screen showing detected Office and Windows status with Ohook and HWID controls" width="860" />
  <br />
</p>

</div>

## Download and Usage

Grab the portable executable from the [latest release](https://github.com/jauzin23/MassDesk/releases/latest) or directly from the [website](https://jauzin23.github.io/MassDesk/).

Windows SmartScreen may display a warning when you first open MassDesk.

## Sources

MassDesk is essentially a frontend for Massgrave's tools. It doesn't host any Microsoft installers or modify the original activation scripts.

The Office catalog comes from [Massgrave's public download links](https://massgrave.dev/office_c2r_links). The activation relies on [MAS](https://github.com/massgravel/Microsoft-Activation-Scripts) and [CAS](https://github.com/gravesoft/CAS).

## Build from Source

You'll need Windows 10 or 11, Node.js and Rust `1.92.0` (defined in [rust-toolchain.toml](rust-toolchain.toml)).

From the root of the repository, run:

```powershell
cd apps/desktop
npm ci
npm run tauri build
```

You'll find the standalone executable at `apps/desktop/src-tauri/target/release/MassDesk.exe`.

If you want to run the app locally for development:

```powershell
npm run tauri dev
```

You can also run the frontend and Rust tests with:

```powershell
npm test
npm run test:rust
```

## Contributing

If you run into any bugs or have something you'd like to see added, feel free to [open an issue](https://github.com/jauzin23/MassDesk/issues). Pull requests are welcome too.

<a href="https://github.com/jauzin23/MassDesk/graphs/contributors">
  <img src="https://contrib.rocks/image?repo=jauzin23/MassDesk" alt="MassDesk contributors" />
</a>

## Star History

<a href="https://www.star-history.com/?repos=jauzin23%2FMassDesk&amp;type=date&amp;legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=jauzin23%2FMassDesk&amp;type=Date&amp;theme=dark" />
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=jauzin23%2FMassDesk&amp;type=Date" />
    <img src="https://api.star-history.com/svg?repos=jauzin23%2FMassDesk&amp;type=Date" alt="MassDesk star history" width="860" />
  </picture>
</a>

## License

MassDesk is licensed under the [GNU General Public License v3.0 (GPL-3.0)](LICENSE).
