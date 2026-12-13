#!/bin/sh
# Installs rak from its GitHub releases, on Linux or macOS:
#
#   curl -fsSL https://raw.githubusercontent.com/ayman3000/rak/main/install.sh | sh
#
# Settings (all optional):
#   RAK_VERSION=v0.1.0-alpha.15   a release; default the newest, pre-releases included
#   RAK_INSTALL_DIR=~/bin        where rak goes; default ~/.local/bin
#
# It downloads the archive for this system, checks it against its published
# SHA-256 checksum, and puts the rak binary in the install folder. Nothing else
# on the system is changed.
set -eu

REPO="${RAK_REPO:-ayman3000/rak}"
INSTALL_DIR="${RAK_INSTALL_DIR:-$HOME/.local/bin}"
VERSION="${RAK_VERSION:-}"

say() { printf '%s\n' "$*"; }
fail() { printf 'rak install: %s\n' "$*" >&2; exit 1; }

# Downloads $1 to the file $2.
fetch() {
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL --retry 2 "$1" -o "$2"
    elif command -v wget >/dev/null 2>&1; then
        wget -q --tries=3 "$1" -O "$2"
    else
        fail "needs curl or wget"
    fi
}

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | cut -d ' ' -f 1
    else
        fail "needs sha256sum or shasum to check the download"
    fi
}

case "$(uname -s)" in
    Linux) os=unknown-linux-musl ;;
    Darwin) os=apple-darwin ;;
    *) fail "no rak build for $(uname -s) yet. With Rust installed: cargo install --git https://github.com/$REPO" ;;
esac
case "$(uname -m)" in
    x86_64 | amd64) arch=x86_64 ;;
    arm64 | aarch64) arch=aarch64 ;;
    *) fail "no rak build for $(uname -m) yet. With Rust installed: cargo install --git https://github.com/$REPO" ;;
esac
target="$arch-$os"

# The highest of the version tags on stdin (v1.2.3, v1.2.3-alpha.10).
newest() {
    awk '{
        tag = $0; v = tag; sub(/^v/, "", v)
        core = v; pre = ""
        dash = index(v, "-"); if (dash) { core = substr(v, 1, dash - 1); pre = substr(v, dash + 1) }
        n = split(core, c, "."); name = pre; num = 0
        dot = index(pre, "."); if (dot) { name = substr(pre, 1, dot - 1); num = substr(pre, dot + 1) + 0 }
        printf "%09d %09d %09d %d %-12s %09d %s\n", c[1], c[2], c[3], (pre == "" ? 1 : 0), name, num, tag
    }' | sort | tail -n 1 | awk '{ print $NF }'
}

tmp=$(mktemp -d)
trap 'rm -rf "${tmp:?}"' EXIT INT TERM

if [ -z "$VERSION" ]; then
    # The newest release, pre-releases included (rak is in alpha). GitHub's
    # list is not in version order (it put alpha.9 before alpha.10), so the
    # versions are compared here: numbers as numbers, a release after its
    # pre-releases.
    fetch "https://api.github.com/repos/$REPO/releases?per_page=100" "$tmp/releases.json" \
        || fail "could not ask GitHub for rak's releases"
    VERSION=$(sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' "$tmp/releases.json" | newest)
    [ -n "$VERSION" ] || fail "found no rak release on GitHub"
fi

archive="rak-$VERSION-$target.tar.gz"
base="${RAK_DOWNLOAD_BASE:-https://github.com/$REPO/releases/download/$VERSION}"
say "Installing rak $VERSION for $target"
fetch "$base/$archive" "$tmp/$archive" || fail "could not download $base/$archive"
fetch "$base/$archive.sha256" "$tmp/$archive.sha256" || fail "could not download the checksum for $archive"

expected=$(cut -d ' ' -f 1 "$tmp/$archive.sha256")
actual=$(sha256 "$tmp/$archive")
[ "$expected" = "$actual" ] || fail "the download does not match its checksum; nothing was installed"

# The version already here, if any, to say what this upgraded from.
before=""
if [ -x "$INSTALL_DIR/rak" ]; then
    before=$("$INSTALL_DIR/rak" --version 2>/dev/null | awk '{ print $2 }') || before=""
fi

tar -xzf "$tmp/$archive" -C "$tmp"
mkdir -p "$INSTALL_DIR"
cp "$tmp/rak-$VERSION-$target/rak" "$INSTALL_DIR/rak.new"
chmod 755 "$INSTALL_DIR/rak.new"
mv -f "$INSTALL_DIR/rak.new" "$INSTALL_DIR/rak"

now=$("$INSTALL_DIR/rak" --version | awk '{ print $2 }')
if [ -n "$before" ] && [ "$before" != "$now" ]; then
    if [ "$(printf 'v%s\nv%s\n' "$before" "$now" | newest)" = "v$now" ]; then
        say "Upgraded rak $before → $now in $INSTALL_DIR/rak"
    else
        say "Went back from rak $before to $now in $INSTALL_DIR/rak"
    fi
else
    say "Installed rak $now to $INSTALL_DIR/rak"
fi
# The profile file for the user's shell, or "fish" (which is not edited).
# Without SHELL (Docker, minimal Linux, `curl | sh` from cron), the login shell
# in the user's account decides: a new bash reads ~/.bashrc, not ~/.profile.
profile_file() {
    shell="${SHELL:-}"
    if [ -z "$shell" ] && command -v getent >/dev/null 2>&1; then
        shell=$(getent passwd "$(id -un)" 2>/dev/null | cut -d: -f7)
    fi
    case "$shell" in
        */zsh) say "$HOME/.zshrc" ;;
        */bash)
            if [ "$(uname -s)" = Darwin ] && [ ! -f "$HOME/.bashrc" ]; then
                say "$HOME/.bash_profile"
            else
                say "$HOME/.bashrc"
            fi ;;
        */fish) say fish ;;
        *) say "$HOME/.profile" ;;
    esac
}

# Where the answer is read from: stdin is this script when it runs as
# `curl ... | sh`, so a person is asked through the terminal. Without one (CI,
# Docker without -t) nobody is asked and nothing is edited.
tty=/dev/tty
have_tty() { (: <"$tty") 2>/dev/null; }

# Asks once to put the install folder on PATH in the shell's profile. Succeeds
# when it is there now (added, or already in the file); fails on no.
offer_path() {
    profile=$1
    shown=$(printf '%s' "$profile" | sed "s|^$HOME/|~/|")
    printf 'Add it to %s now? [Y/n] ' "$shown"
    answer=""
    read -r answer <"$tty" || answer=n
    case "$answer" in
        "" | [Yy] | [Yy][Ee][Ss]) ;;
        *) return 1 ;;
    esac
    if grep -F -q -- "$INSTALL_DIR" "$profile" 2>/dev/null; then
        say "$shown already mentions $INSTALL_DIR; left as it is."
    else
        printf '\n# Added by the rak installer: rak'"'"'s folder on PATH\nexport PATH="%s:$PATH"\n' "$INSTALL_DIR" >>"$profile" \
            || return 1
        say "Added it to $shown."
    fi
}

case ":$PATH:" in
    *":$INSTALL_DIR:"*) ;;
    *)
        say ""
        profile=$(profile_file)
        if ! have_tty; then
            say "$INSTALL_DIR is not on your PATH. Add this line to your shell's profile:"
            say "  export PATH=\"$INSTALL_DIR:\$PATH\""
        elif [ "$profile" = fish ]; then
            say "$INSTALL_DIR is not on your PATH. In fish, add it with:"
            say "  fish_add_path $INSTALL_DIR"
        elif grep -F -q -- "$INSTALL_DIR" "$profile" 2>/dev/null; then
            say "$INSTALL_DIR is in $(printf '%s' "$profile" | sed "s|^$HOME/|~/|") but not in this terminal yet."
            say "Open a new terminal, or run: export PATH=\"$INSTALL_DIR:\$PATH\""
        else
            say "$INSTALL_DIR is not on your PATH."
            if offer_path "$profile"; then
                say "Open a new terminal, or run: export PATH=\"$INSTALL_DIR:\$PATH\""
            else
                say "Add this line to your shell's profile:"
                say "  export PATH=\"$INSTALL_DIR:\$PATH\""
            fi
        fi
        say "To run it right now: $INSTALL_DIR/rak" ;;
esac
# Set up already (a key file): nothing more to do. Only whether the file
# exists is checked; it is never read.
config="${XDG_CONFIG_HOME:-$HOME/.config}/rak/.env"
say ""
if [ -f "$config" ]; then
    say "Start a chat with: rak"
else
    say "Next: run  rak  — the first time, it asks for a provider, its key and a model."
fi
