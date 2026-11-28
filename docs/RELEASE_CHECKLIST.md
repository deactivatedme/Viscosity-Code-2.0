# Release checklist

1. Update the workspace version in `Cargo.toml`, the desktop version in
   `src-tauri/tauri.conf.json`, the Windows MSI version in `src-tauri/tauri.windows.conf.json`,
   and the versions in `package.json` and `package-lock.json`. Refresh `Cargo.lock`.
   Check installer filenames in the docs and keep the tag aligned with the version.
2. Run `npm run check` and `npm run e2e` on Linux. Record the pass, fail, and skip counts.
3. Run the live CLI, ACP, mission, arena and Shadow Review cases with
   `VISCOSITY_REAL_AGENTS=1 cargo test -p viscosityd --test agents -- --nocapture --test-threads=1`.
   Then run `VISCOSITY_REAL_AGENTS=1 npm run e2e -- e2e/agents-real.spec.ts`.
   Use disposable test repos and record the vendor operations, including sign-in or billing gates.
4. Run `npm run e2e:desktop` and `npm run smoke:desktop`.
5. Build Linux Debian and AppImage with `npm run dist` and build `viscosityd` in release mode.
   Inspect the Debian package with `dpkg-deb --info` and `--contents`, then run both desktop
   checks against its extracted release binary. Compare the bundled helper's SHA-256 with the
   standalone release binary. Check that standard bundles exclude personal artwork. Keep any
   opt-in personal package separate and record its checksum separately. Build Windows NSIS/MSI
   and macOS DMG on their respective platforms and record unavailable artifacts.
6. Run `cargo audit`, `npm audit --omit=dev`, and `npm audit`. Record remaining advisories and
   their dependency paths.
7. On Windows, manually check per-user install and removal, Start Menu launch, folder arguments,
   WebView2 bootstrap, ConPTY and shell discovery, Credential Manager, and notifications.
   On macOS, check DMG install and launch, Keychain, terminal, and notifications.
8. Record the exact size and a SHA-256 checksum for each artifact. Confirm which artifacts are
   unsigned. Test clean install and upgrade on each platform before describing them as verified.
9. Write release notes with verified behavior, known failures, platform limitations, and audit
   results. The installer workflow only uploads artifacts. Publication is the owner's decision.
