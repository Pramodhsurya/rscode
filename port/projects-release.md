RSCode with several projects in one window, and an import that takes over your settings, extensions and open projects from VS Code or VSCodium.

| System | File |
|---|---|
| Mac with an Apple chip | `RSCode-*-darwin-arm64.zip` |
| Mac with an Intel chip | `RSCode-*-darwin-x64.zip` |
| Windows, for your account only | `RSCodeUserSetup-x64-*.exe` |
| Windows, for all accounts | `RSCodeSystemSetup-x64-*.exe` |
| Linux | `.deb`, `.rpm`, `.pacman`, `.flatpak`, `.snap`, `.AppImage` or `.tar.gz`, each for x64 and arm64 |

The apps are not signed with a paid certificate. On a Mac, after unpacking a download from a browser, run `xattr -dr com.apple.quarantine RSCode.app` once. On Windows, choose "More info" and "Run anyway".

These builds do not update themselves: install a newer release over the old one. `SHA256SUMS` lists the checksums.
