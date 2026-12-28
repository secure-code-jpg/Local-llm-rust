#!/bin/sh
# Run from the extracted release. Never start a service or grant file access.
set -eu
umask 077
case "$HOME" in
    *[!a-zA-Z0-9_./-]*|'') echo "Use a simple absolute home directory." >&2; exit 1 ;;
    /*) ;;
    *) exit 1 ;;
esac
cd "$(dirname "$0")"
dest="$HOME/.local/lib/local-llm-npu"
if [ -e "$dest" ] || [ -L "$dest" ]; then
    echo "Move the existing local-llm-npu installation aside before installing." >&2
    exit 1
fi
mkdir -p "$HOME/.local/lib" "$HOME/.local/share/applications" "$HOME/.config/systemd/user"
mkdir "$dest"
cp -a engine local-llm-npu LICENSE* THIRD-PARTY.txt NPU.md "$dest/"
install -m 0600 local-llm-agent.service "$HOME/.config/systemd/user/local-llm-agent.service"
cat > "$HOME/.local/share/applications/io.github.secure_code_jpg.LocalLlm.NPU.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Local LLM · Intel NPU
Exec=$dest/local-llm-npu chat
Icon=io.github.secure_code_jpg.LocalLlm
Categories=Utility;
Terminal=false
DESKTOP
echo "NPU companion installed. The folder agent stays off until you enable it."
"$dest/local-llm-npu" check
