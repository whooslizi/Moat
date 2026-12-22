#!/usr/bin/env bash
# Builds libmoat_core.so (Rust) and libtsshim.so (Go) for each ABI into app/src/main/jniLibs,
# then generates the Kotlin bindings. Usage: ./build-core.sh [debug|release]   (default release)
set -euo pipefail
cd "$(dirname "$0")"

PROFILE="${1:-release}"
ABIS=(arm64-v8a x86_64)
API=29
export PATH="$HOME/.cargo/bin:$PATH" # rustup's cargo, not Homebrew's (which has no Android targets)

SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Library/Android/sdk}}"
NDK="${ANDROID_NDK_HOME:-$SDK/ndk/28.2.13676358}"
HOST_TAG="$(uname -s | tr '[:upper:]' '[:lower:]')-x86_64" # NDK ships x86_64 host dirs on macOS too
CLANG_DIR="$NDK/toolchains/llvm/prebuilt/$HOST_TAG/bin"
export ANDROID_NDK_HOME="$NDK"

JNI=app/src/main/jniLibs
# Compile out Tailscale features tsnet doesn't need here. logtail must stay out: no log upload.
# Keep: dns, netstack, useexitnode, useroutes, nattraversal, portmapper, androiddns (Go has no resolv.conf on Android), ipnbus.
TS_TAGS="ts_omit_logtail,ts_omit_ssh,ts_omit_taildrop,ts_omit_drive,ts_omit_aws,ts_omit_bird,ts_omit_kube,ts_omit_tap,ts_omit_tpm,ts_omit_synology,ts_omit_systray,ts_omit_serve,ts_omit_webclient,ts_omit_completion,ts_omit_capture,ts_omit_debugeventbus,ts_omit_debugportmapper,ts_omit_doctor,ts_omit_clientupdate,ts_omit_relayserver,ts_omit_advertiseexitnode,ts_omit_advertiseroutes,ts_omit_appconnectors,ts_omit_tailnetlock,ts_omit_wakeonlan,ts_omit_iptables,ts_omit_networkmanager,ts_omit_resolved,ts_omit_dbus,ts_omit_linuxdnsfight,ts_omit_sdnotify,ts_omit_syslog,ts_omit_desktop_sessions,ts_omit_qrcodes,ts_omit_flashappliance,ts_omit_acme,ts_omit_cloud,ts_omit_posture,ts_omit_netlog,ts_omit_webbrowser,ts_omit_colorable,ts_omit_outboundproxy,ts_omit_portlist,ts_omit_usermetrics,ts_omit_tundevstats,ts_omit_captiveportal,ts_omit_debug,ts_omit_peerapiserver,ts_omit_c2n,ts_omit_linkspeed,ts_omit_runtimemetrics,ts_omit_cliconndiag,ts_omit_hujsonconf,ts_omit_syspolicy,ts_omit_remoteconfig,ts_omit_identityfederation,ts_omit_oauthkey,ts_omit_gro,ts_omit_conn25,ts_omit_listenrawdisco,ts_omit_favorites,ts_omit_ace,ts_omit_unixsocketidentity,ts_omit_serviceclientprefs,ts_omit_osrouter,ts_omit_routecheck,ts_omit_bakedroots,ts_omit_cachenetmap,ts_omit_clientmetrics,ts_omit_dnsresolvecache,ts_omit_peerapiclient"

for ABI in "${ABIS[@]}"; do
  case "$ABI" in
    arm64-v8a) GOARCH=arm64; TRIPLE=aarch64-linux-android ;;
    x86_64)    GOARCH=amd64; TRIPLE=x86_64-linux-android ;;
  esac
  mkdir -p "$JNI/$ABI"
  echo "== tsshim $ABI"
  (cd tsshim && CGO_ENABLED=1 GOOS=android GOARCH=$GOARCH CC="$CLANG_DIR/${TRIPLE}${API}-clang" \
    go build -buildmode=c-shared -trimpath -tags "$TS_TAGS" -ldflags="-s -w" -o "../$JNI/$ABI/libtsshim.so" .)
  rm -f "$JNI/$ABI/libtsshim.h"
done

echo "== moat_core"
CARGO_FLAGS=()
[ "$PROFILE" = release ] && CARGO_FLAGS+=(--release)
(cd core && cargo ndk --platform $API $(printf -- '-t %s ' "${ABIS[@]}") -o "../$JNI" build -p moat_core ${CARGO_FLAGS[@]+"${CARGO_FLAGS[@]}"})
rm -f "$JNI"/*/libboringtun.so # boringtun's own cdylib; it is statically linked into moat_core

echo "== kotlin bindings"
# Release .so files are stripped of UniFFI metadata, so generate from an unstripped host build.
EXT=so; [ "$(uname -s)" = Darwin ] && EXT=dylib
(cd core && cargo build -q -p moat_core && \
  cargo run -q -p uniffi-bindgen -- generate --library "target/debug/libmoat_core.$EXT" --language kotlin --out-dir ../app/src/main/java --no-format)

ls -l "$JNI"/*/*.so
