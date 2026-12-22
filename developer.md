# Developing Moat

Moat has three parts:

| Part | Language | What it does |
|---|---|---|
| `core/` | Rust | The engine: tun loop, userspace TCP/IP (smoltcp), DNS server and encrypted resolvers, rules, routing, WireGuard (boringtun), anti-censorship. Exposed to Kotlin through UniFFI. |
| `tsshim/` | Go | A small tsnet (Tailscale) wrapper with a C ABI. The core loads it at runtime with `dlopen` and uses it only for tailnet and exit-node traffic. |
| `app/` | Kotlin, Compose | Thin Android layer: VpnService, settings, list downloads, UI. |

[CLAUDE.md](CLAUDE.md) is the detailed reference: every file's purpose, exact design rules, and every trap hit so far. Read it before changing behaviour, and update it in the same commit when something it says stops being true.

## Setup

You need:

| Tool | Version | Notes |
|---|---|---|
| Rust | stable (1.100) | Install via rustup, then `rustup target add aarch64-linux-android x86_64-linux-android`. |
| cargo-ndk | 4.x | `cargo install cargo-ndk` |
| Android SDK | platform 37, build-tools 36 | Via Android Studio or `sdkmanager`. |
| Android NDK | 28.2.13676358 | `sdkmanager "ndk;28.2.13676358"`. Override with `ANDROID_NDK_HOME`. |
| Go | 1.27 | Matches `tsshim/go.mod`. |
| JDK | 21 | |

Gradle comes from the wrapper (`./gradlew`).

On macOS, Homebrew's Rust can shadow rustup's and has no Android targets. `build-core.sh` puts `~/.cargo/bin` first on PATH to avoid this.

Create `local.properties` with `sdk.dir=/path/to/Android/sdk` if `ANDROID_HOME` isn't set.

Don't keep the checkout in an iCloud-synced folder (such as `~/Documents` with Desktop & Documents sync). iCloud creates `file 2.ext` copies in build folders and breaks the build. If it happens, run `rm -rf app/build`.

## Build

```sh
./build-core.sh            # Go shim + Rust core for arm64-v8a and x86_64, then Kotlin bindings
./gradlew installDebug     # build and install on a connected device or emulator
```

`build-core.sh debug` builds the Rust core unoptimized, which is faster but much slower at runtime. Its outputs are gitignored and must be rebuilt after any Rust or Go change:

- `app/src/main/jniLibs/<abi>/lib{moat_core,tsshim}.so`
- `app/src/main/java/uniffi/moat_core/moat_core.kt`

## Test

```sh
cd core && cargo test --lib                      # unit tests, offline
cd core && cargo test --lib -- --ignored live_   # DoH/DoT/DoQ against real resolvers
cd tsshim && go vet ./...
./gradlew :app:testDebugUnitTest                 # Kotlin JVM tests
```

What gets tests:

- **Byte-level code:** packet parsing and building, desync, DNS framing, list parsing, proxy handshakes, the netstack (a two-stack loopback test covers accept, data, backpressure, FIN and RST).
- **Security logic:** the DNS decision order, flow block rules, routing and tailnet-first, and fail-closed paths.

Add a test whenever you touch either kind.

## On a device or emulator

```sh
emulator -avd <name> -no-window -no-audio &
./gradlew installDebug
adb shell appops set app.moat ACTIVATE_VPN allow     # skip the consent dialog
adb shell am start -n app.moat/.MainActivity          # then tap the power button
```

`adb shell` traffic goes through the VPN, so the shell works as a test client:

```sh
adb shell ping -c1 -W2 example.com        # shows the resolved IP, or "unknown host" if blocked
adb shell nc -z -w3 1.1.1.1 853           # "Connection refused" = Moat sent RST
adb shell '(printf "GET / HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n"; sleep 5) | nc -w8 example.com 80'
adb logcat | grep " moat "                 # core logs
```

Play Store system images have no `curl`. Toybox `nc` quits when stdin closes, hence the `sleep`. To change settings without the UI:

1. Force-stop the app.
2. Push a prefs XML and copy it into place with `run-as app.moat`.

See CLAUDE.md for the details and key names.

## How a connection flows

1. An app's packet arrives on the tun. The engine parses it.
2. A new TCP connection: the SYN is held. A task looks up the app (UID), checks the rules, picks a route and dials the destination.
   - The dial succeeds: the SYN is handed to smoltcp, which completes the handshake, and bytes are pumped both ways.
   - The dial fails, or the flow is blocked: smoltcp answers RST.
3. UDP to port 53 goes to the local DNS server:
   - Allow rules, block rules, ad lists and bypass blocking are checked in that order.
   - The query is then forwarded over DoH/DoT/DoQ, or answered NXDOMAIN.
4. Other UDP gets a per-flow task with the same checks and routing, and a 60 s idle timeout.
5. Settings changes arrive as one JSON string. The core builds a new immutable state and swaps it in. Open connections keep the state they started with.

## Config

The UI stores settings in SharedPreferences. `Prefs.configJson()` turns them into the JSON that `core/src/config.rs` parses. To add a setting:

1. Add a field to `Config` (or a sub-struct) with a serde default.
2. Use it in the core.
3. Write it in `Prefs.configJson()`.
4. Add the UI control. Write it through `Prefs.update`, which reloads the VPN.
5. Settings that change the tun itself (addresses, routes, disallowed apps) must also go in `Prefs.tunKey()`, so the VPN restarts instead of reconfiguring.

## Size

Target: about 10 MB per ABI APK. Check after any dependency change:

```sh
./build-core.sh && ./gradlew assembleRelease && ls -l app/build/outputs/apk/release/
```

The Go shim is most of the size. Tailscale features are compiled out with `ts_omit_*` tags in `build-core.sh`. Never remove:

- `ts_omit_logtail`: it guarantees no log upload.
- The `androiddns` feature: Go needs it to resolve names on Android.

## Release

- **Dev builds:** every push to the default branch (`eoleun`) publishes a normal GitHub release tagged `0.1.<run>` (marked latest) with that commit's APKs, named `moat-0.1.<run>-<abi>.apk`, and deletes older dev releases. `<run>` is the CI run number, so the version and versionCode go up on every push. Change `DEV_SERIES` in ci.yml to start a new series; keep 1.0 for the first official release. It isn't a pre-release, and the tag changes every build, because Obtainium skips pre-releases and only sees an update when the tag changes. They're signed release builds if the secrets below are set, otherwise debug builds. Debug builds get a new CI debug key each run, so installing one over another needs an uninstall first.
- **Stable releases:** push a tag `vX.Y.Z`. CI builds signed APKs and creates a GitHub release. It fails if the secrets are missing.

Repository secrets:

| Secret | Value |
|---|---|
| `MOAT_KEYSTORE_B64` | `base64 -i release.jks` |
| `MOAT_KEYSTORE_PASSWORD` | keystore password |
| `MOAT_KEY_ALIAS` | key alias |
| `MOAT_KEY_PASSWORD` | key password |

Locally, set `MOAT_KEYSTORE` (a path) and the other three variables, then run `./gradlew assembleRelease`. `MOAT_VERSION` and `MOAT_VERSION_CODE` set the version; CI derives them from the tag and run number.

Keep the keystore out of the repo (`*.jks` is gitignored). Losing it means users must uninstall to update.

Dependabot (`.github/dependabot.yml`) opens one grouped update PR per ecosystem each week: Rust crates, Go modules, Gradle and GitHub Actions. Once CI passes on a PR, CI merges it by itself, unless an update is breaking (a major bump, or a minor bump of a 0.x version). Breaking ones get the `breaking` label and wait for you. Dependabot rebases PRs that conflict, and CI runs again. The Compose BOM is held below 2026.11 until compileSdk 37.1 is installed.

## Conventions

- Conventional Commits (`feat:`, `fix:`, `docs:` and so on).
- Make the smallest change that fully works. Mark known limits in code with `// shortcut: <limit>, <when to upgrade>`. List them with `grep -rn "shortcut:" core/src app/src tsshim`.
- UI copy is terse, sentence case, with no exclamation marks.
- Keep the Go shim minimal. New Tailscale features go in Rust/Kotlin where possible.
- Update CLAUDE.md, and docs.md for user-visible changes, in the same commit.
