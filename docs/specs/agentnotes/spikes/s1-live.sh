#!/usr/bin/env bash
# S1 live check for Agents Notes on Hyprland (docs/specs/agentnotes/plan.md, U2).
# usage: s1-live.sh BIN OUT_DIR BACKEND   (BACKEND is wayland or x11)
# Runs on an empty workspace. Every keystroke first checks that the focused window is the one this
# script started (or the file portal it opened), so nothing is ever typed into another window.
# Data is synthetic. Prints RESULT lines; screenshots land in OUT_DIR.
set -u
BIN=$1 OUT=$2 BACKEND=$3
mkdir -p "$OUT/fixtures/pasta"
F=$OUT/fixtures
printf '# Nota de teste\n\nLinha inicial.\n' >"$F/nota.md"
printf '\xff\xfe nota' >"$F/invalida.md"
head -c 17825792 /dev/zero | tr '\0' 'a' >"$F/grande.md"
export AGENTNOTES_DATA_DIR=$OUT/data
PID=

json() { python3 -I -c "import json,sys; d=json.load(sys.stdin); $1"; }
result() { printf 'RESULT %s %s %s %s\n' "$BACKEND" "$1" "$2" "${3:-}"; }

window_of() { # the client of pid $1: "x y w h" or nothing
	hyprctl clients -j | json "
for c in d:
    if c['pid'] == $1:
        print(*c['at'], *c['size']); break"
}
active() { hyprctl activewindow -j | json "print(d.get('pid', -1), d.get('class', ''))"; }
guard() { # $1: "app" or "portal"
	read -r apid aclass <<<"$(active)"
	if [ "$1" = app ] && [ "$apid" = "$PID" ]; then return 0; fi
	if [ "$1" = portal ] && [ "$aclass" = xdg-desktop-portal-gtk ]; then return 0; fi
	echo "GUARD: focused window is pid=$apid class=$aclass, not $1; stopping" >&2
	stop_app
	exit 3
}
keys() { guard app; wtype "$@"; sleep 0.4; }
shot() {
	read -r x y w h <<<"$(window_of "$PID")"
	grim -g "$x,$y ${w}x$h" "$OUT/$BACKEND-$1.png" && result "shot:$1" saved "$OUT/$BACKEND-$1.png"
}
launch() {
	if [ "$BACKEND" = x11 ]; then
		env -u WAYLAND_DISPLAY "$BIN" "$@" >>"$OUT/$BACKEND.log" 2>&1 &
	else
		"$BIN" "$@" >>"$OUT/$BACKEND.log" 2>&1 &
	fi
	PID=$!
	for _ in $(seq 1 100); do
		[ -n "$(window_of "$PID")" ] && break
		sleep 0.2
	done
	if [ -z "$(window_of "$PID")" ]; then
		result launch FAIL "no window for pid $PID"
		stop_app
		return 1
	fi
	hyprctl dispatch focuswindow "pid:$PID" >/dev/null
	sleep 1
}
stop_app() {
	[ -z "$PID" ] && return
	if kill -0 "$PID" 2>/dev/null; then
		read -r apid _ <<<"$(active)"
		[ "$apid" = "$PID" ] && wtype -M ctrl q -m ctrl
		for _ in $(seq 1 25); do kill -0 "$PID" 2>/dev/null || break; sleep 0.2; done
		if kill -0 "$PID" 2>/dev/null; then kill "$PID"; result quit FAIL "ctrl-q left pid $PID running"; else result quit PASS; fi
	fi
	wait "$PID" 2>/dev/null
	PID=
}
clipboard() { wl-paste -n 2>/dev/null; }

PREVIOUS=$(hyprctl activeworkspace -j | json "print(d['id'])")
hyprctl dispatch workspace empty >/dev/null
trap 'stop_app; hyprctl dispatch workspace "$PREVIOUS" >/dev/null' EXIT

# 1. Opens, at the display's scale.
launch "$F/nota.md" || exit 1
read -r _ _ w h <<<"$(window_of "$PID")"
result window PASS "${w}x$h scale=$(hyprctl monitors -j | json "print(d[0]['scale'])")"
shot open

# 2. ASCII typed by wtype arrives (the control: a failure here is wtype's or the backend's, not
# the accents'); then accented text arrives intact, and copy-out reaches wl-paste.
ORIGINAL="# Nota de teste

Linha inicial.
"
ASCII='ascii ok '
keys "$ASCII"
keys -M ctrl a -m ctrl
keys -M ctrl c -m ctrl
GOT=$(clipboard; printf x)
GOT=${GOT%x}
[ "$GOT" = "$ASCII$ORIGINAL" ] && result ascii PASS || result ascii FAIL "$(printf %q "$GOT")"
keys -M ctrl -k Home -m ctrl
TYPED='ação, ñ, ü, €, “aspas” ok '
keys "$TYPED"
keys -M ctrl a -m ctrl
keys -M ctrl c -m ctrl
EXPECTED="$TYPED$ASCII$ORIGINAL"
GOT=$(clipboard; printf x)
GOT=${GOT%x}
[ "$GOT" = "$EXPECTED" ] && result type+copy PASS || result type+copy FAIL "$(printf %q "$GOT")"
shot typed

# 3. Text put on the clipboard with wl-copy pastes in intact.
keys -M ctrl -k End -m ctrl
printf 'colado: ñ €' | wl-copy
sleep 0.3
keys -M ctrl v -m ctrl
keys -M ctrl a -m ctrl
keys -M ctrl c -m ctrl
GOT=$(clipboard)
case "$GOT" in *'Linha inicial.'?'colado: ñ €' | *'Linha inicial.colado: ñ €' | *'colado: ñ €') result paste PASS ;; *) result paste FAIL "$(printf %q "${GOT: -40}")" ;; esac
shot pasted

# 4. The folder picker returns a path through xdg-desktop-portal.
keys -M ctrl -M shift o -m shift -m ctrl
for _ in $(seq 1 40); do
	read -r _ aclass <<<"$(active)"
	[ "$aclass" = xdg-desktop-portal-gtk ] && break
	sleep 0.25
done
if [ "$aclass" = xdg-desktop-portal-gtk ]; then
	guard portal; wtype -M ctrl l -m ctrl; sleep 0.5
	guard portal; wtype "$F/pasta/"; sleep 0.5
	guard portal; wtype -k Return; sleep 1
	read -r _ aclass <<<"$(active)"
	if [ "$aclass" = xdg-desktop-portal-gtk ]; then guard portal; wtype -k Return; sleep 1; fi
	read -r apid aclass <<<"$(active)"
	[ "$apid" = "$PID" ] && result picker closed "caption in $BACKEND-picker.png" || result picker FAIL "focus is $aclass"
else
	result picker FAIL "no portal window"
fi
shot picker

# 5. A half-screen tile shows no clipping.
hyprctl dispatch setfloating "pid:$PID" >/dev/null
hyprctl dispatch resizewindowpixel "exact 640 800,pid:$PID" >/dev/null
hyprctl dispatch movewindowpixel "exact 0 0,pid:$PID" >/dev/null
sleep 1
shot half
stop_app

# 6. Bad inputs: a folder, a note over 16 MB, invalid UTF-8.
for bad in pasta grande.md invalida.md; do
	launch "$F/$bad" || continue
	shot "bad-${bad%.md}"
	stop_app
done

# 7. fcitx5: which input method is active (composition needs a configured IM).
result fcitx5 info "running=$(pgrep -x fcitx5 >/dev/null && echo yes || echo no) im=$(fcitx5-remote -n 2>/dev/null)"
echo S1_LIVE_DONE
