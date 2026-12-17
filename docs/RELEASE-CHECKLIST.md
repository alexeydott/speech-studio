# Release documentation checklist

Complete this in the release commit **before** pushing a version tag or running **Windows release** with `publish=true`.

1. Update all README editions: [English](../README.md), [Russian](../README.ru.md), [Spanish](../README.es.md), [French](../README.fr.md), [Portuguese](../README.pt.md) and [Chinese](../README.zh.md). Review changes in features, installation, upgrades, platform availability and prerequisites; keep the same facts and release links in each translated `fork-release` section. If another README language is added, include it here and in the site and release news.
2. Update the [user guide](USER-GUIDE.md), [agent index](../llms.txt) and other guides affected by the release. Date the [changelog](../CHANGELOG.md) and add the release entry to [in-app news](../frontend/src/data/news.json) in all supported languages. Keep historical release notes and benchmark labels tied to the version tested.
3. Update the translated fork download note if the packages or instructions changed. Regenerate the site and check the release version, locale coverage, and links:
   ```sh
   node scripts/build-pages.mjs --pages-only
   node scripts/check-release-docs.mjs
   git diff --check
   ```
   Use the exact fork tag URL for Windows downloads, not `/releases/latest`: GitHub can omit prereleases there. Keep upstream macOS/Linux downloads separate. If the package inventory changed, also check the README download tables with `cargo run -p speech-server --example readme-downloads`.
4. Review the translated prose and changed links; the script checks consistency, not translation quality. The Windows publisher runs it for version tags and for manual publishing. Commit the generated pages and documentation with the release changes. Run the [build-only Windows workflow](../desktop/src-tauri/STAGING.md#сборка-в-github-actions) on that commit before publishing.
5. After publication, check SHA-256 for the standalone EXE, NSIS installer and portable ZIP. Run the downloaded standalone EXE through the fresh-folder check in scripts/check-windows-standalone.ps1. Verify the Tauri updater signature with `cargo run --locked -p speech-server --example verify-windows-updater -- <installer.exe> <installer.exe.sig>`, and confirm the [live Windows update feed](https://raw.githubusercontent.com/alexeydott/speech-studio/windows-updates/latest.json) points to the signed installer for the same version.

For releases that include acting components, verify the exact staged build against
the [acting guide](USER-GUIDE.md#experimental-acting-tools) with flags off and on.
Confirm local editor boundaries, storage paths, batch cancellation and separate
take approval. Document the line pilot only if that build contains it, and keep
unsupported capabilities and unverified engines out of release claims. In each
language, use the names readers see in the app and give the actual click path.
Keep internal milestone labels and language identifiers in developer or API
documentation, not in user guides, tooltips or release notes. Source
code, mock HTTP tests and an installer version are not listening-quality evidence.
