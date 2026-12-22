#!/bin/sh
# Installs a Linux package of Ukoo on a bare system, opens it on a virtual screen, checks setup's page loads and that
# `ukoo` finds its libraries, and takes it off: opens.sh <Ukoo-linux.deb or .AppImage>. For a container, as root: linux.yml runs it.
set -eu
package=$1
screen="xvfb-run -a dbus-run-session --"
say() { printf '\n== %s\n' "$*"; }

say "Installing"
export DEBIAN_FRONTEND=noninteractive
case $package in
  *.deb)
    apt-get update -qq
    cp "$package" /tmp/Ukoo-linux.deb
    apt-get install -y -qq --no-install-recommends /tmp/Ukoo-linux.deb xvfb xauth dbus procps ca-certificates >/dev/null
    app=/usr/bin/ukoo-app
    ;;
  *)
    # What every desktop has, and a container hasn't: a screen, text and fonts, sound, graphics. AppImages leave these out.
    if command -v dnf >/dev/null; then
      dnf install -y -q xorg-x11-server-Xvfb xorg-x11-xauth dbus-daemon procps-ng alsa-lib mesa-libEGL mesa-libGL mesa-libgbm libglvnd-gles ca-certificates fuse3 \
        fontconfig freetype fribidi harfbuzz libthai gmp dejavu-sans-fonts libX11 libX11-xcb libxcb libgpg-error e2fsprogs-libs >/dev/null
    else
      apt-get update -qq
      asound=libasound2; apt-cache show libasound2t64 >/dev/null 2>&1 && asound=libasound2t64
      apt-get install -y -qq --no-install-recommends xvfb xauth dbus procps $asound libegl1 libgl1 libgbm1 libgles2 ca-certificates fuse3 fontconfig \
        fonts-dejavu-core libx11-6 libx11-xcb1 libxcb1 libfreetype6 libfribidi0 libharfbuzz0b libthai0 libgmp10 libgpg-error0 libcom-err2 libexpat1 zlib1g >/dev/null
    fi
    app=/tmp/Ukoo.AppImage
    cp "$package" "$app" && chmod +x "$app"
    ;;
esac

say "Opening"
export HOME=/tmp/home && mkdir -p "$HOME"
# WebKitGTK's own sandbox refuses root in a container.
export WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1
# Never counted as an install by the live site.
export UKOO_ACCOUNTS=http://127.0.0.1:9
$screen "$app" >/tmp/app.log 2>&1 &
tries=0
until grep -q "the page loaded" /tmp/app.log; do
  tries=$((tries + 1))
  if [ "$tries" -gt 60 ]; then echo "The page never loaded:"; cat /tmp/app.log "$HOME"/.ukoo/logs/* 2>/dev/null; exit 1; fi
  sleep 1
done
[ -f "$HOME/.ukoo/models/keywords/any-voice.onnx" ] || { echo "The \"Hey Fren\" detector isn't in place"; exit 1; }
pgrep -f "setup --serve" >/dev/null || { echo "Setup isn't running"; exit 1; }
echo "Setup's page loaded in $tries s"
# Setup's first look online is for the list of Minds: it fails where the certificates aren't found.
sleep 5
if grep -h "couldn't look for new Minds" "$HOME"/.ukoo/logs/*; then echo "Downloads don't work"; exit 1; fi

say "Opening it again"
$screen "$app" >/tmp/again.log 2>&1
sleep 2
grep -q "the window comes up" /tmp/app.log || { echo "The first one's window didn't come up"; cat /tmp/app.log /tmp/again.log; exit 1; }

say "Quitting"
pkill -TERM -x ukoo-app || pkill -TERM -f ukoo-app
sleep 3

case $package in *.deb)
  say "Taking it off"
  ldd /usr/bin/ukoo | grep "not found" && { echo "ukoo can't find its libraries"; exit 1; }
  dpkg -r ukoo >/dev/null
  if [ -e /usr/bin/ukoo ] || [ -e /usr/bin/ukoo-app ] || [ -e /usr/lib/Ukoo ]; then echo "Something of it stays"; exit 1; fi
esac
say "Works"
