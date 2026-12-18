#!/system/bin/sh
# RemoteSH installer hook (KernelSU / APatch / Magisk).
# Mount-free module: no /system overlay is created.

VERSION="$(grep '^version=' "$MODPATH/module.prop" 2>/dev/null | cut -d= -f2 | tr -d '\r\n')"
[ -n "$VERSION" ] || VERSION="v1.1.0"

ui_print "----------------------------------------"
ui_print " RemoteSH ${VERSION} (arm64-v8a, mount-free)"
ui_print " SSH (Dropbear) + playit.gg + Remote Screen"
ui_print "----------------------------------------"

ABI="$(getprop ro.product.cpu.abi 2>/dev/null)"
case "$ABI" in
  arm64-v8a) ui_print "- Architecture: $ABI (OK)" ;;
  *) abort "Unsupported ABI: ${ABI:-unknown} (requires arm64-v8a)" ;;
esac

if [ -n "${KSU:-}" ]; then
  MANAGER="KernelSU"
elif [ -n "${APATCH:-}" ]; then
  MANAGER="APatch"
elif [ -n "${MAGISK_VER_CODE:-}" ]; then
  MANAGER="Magisk"
else
  MANAGER="Root manager"
fi
ui_print "- Environment: $MANAGER"

set_perm_recursive "$MODPATH" 0 0 0755 0644
set_perm "$MODPATH/service.sh" 0 0 0755
set_perm "$MODPATH/action.sh" 0 0 0755
set_perm "$MODPATH/uninstall.sh" 0 0 0755
if [ -d "$MODPATH/bin/arm64-v8a" ]; then
  set_perm_recursive "$MODPATH/bin/arm64-v8a" 0 0 0755 0755
fi
# Note: do NOT override webroot/ SELinux context; KernelSU manages webroot automatically.

BIN_OK=0
BIN_MISSING=""
for b in rmshctl rmsh_dropbear dropbearkey rmsh_playitd playit-cli; do
  if [ -x "$MODPATH/bin/arm64-v8a/$b" ]; then
    BIN_OK=$((BIN_OK + 1))
  else
    BIN_MISSING="${BIN_MISSING:+$BIN_MISSING }$b"
  fi
done
if [ "$BIN_OK" -eq 5 ]; then
  ui_print "- Binaries: 5/5 ready"
else
  ui_print "- Binaries: $BIN_OK/5 ready (missing: $BIN_MISSING)"
fi

if [ -f "$MODPATH/webroot/index.html" ] && [ -f "$MODPATH/webroot/scrcpy-server" ]; then
  ui_print "- WebUI & scrcpy-server: ready"
else
  ui_print "- WebUI & scrcpy-server: warning (missing index.html or scrcpy-server)"
fi

if [ -x /data/adb/ksu/bin/ksu_susfs ] || [ -x /data/adb/ksu/bin/susfs ]; then
  ui_print "- SuSFS: detected (auto-hide ready)"
else
  ui_print "- SuSFS: not detected (skipped)"
fi

ui_print "- Storage: /data/adb/remotesh, /data/misc_ce/0/remotesh/secret, /dev/remotesh"
ui_print "- Reboot, then open WebUI to link playit.gg, set password, and start SSH"
